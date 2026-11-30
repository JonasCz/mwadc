# 06 — Driver structure and FPGA register map (stock firmware)

Sources: `ProCaptureForLinux_1.3.4458/src` (GPL shim: `sources/`, `public/`), closed `ProCaptureLib_64.lib`
(symbols via `nm`, offsets via `objdump -d`; disassembly saved during analysis), Windows driver strings for
cross-checks. Everything in §3 was recovered from disassembly of the closed lib — treat offsets as "very likely",
not datasheet-grade, until confirmed by poking BAR0 on hardware.

Confirmed on hardware via the Windows hidden property 0x40000006 (2026-11-19): +0x08 product id 0x104, +0x18 link status
0x201, +0x28 memory size 0x10000000, +0x3C reference clock 0x0B2D05E0 (187.5 MHz), capture block +0x2020 control word
(0 idle, 0x3 while the writer runs); the H/V window registers +0x2024..0x202C read 0 even while capturing.

## 1. Driver architecture

```
userspace (SDK libMWCapture / V4L2 / ALSA)
   │ ioctls on /dev/videoN (+ /dev/mw-eventN for notifications)
   ▼
sources/avstream/v4l2.c, mw-event-*.c, alsa.c, capture.c   ← GPL shim: PCI probe, V4L2/ALSA glue, IRQ, DMA mem
   │ xi_driver_* / mw_stream_ioctl / video_capture_* / xi_* HAL
   ▼
ProCaptureLib_64.lib (closed, ~13k lines of C equivalent)   ← front-end drivers (adv7842, adv7180, adv761x, gv7601,
                                                               xilinx HDMI/SDI RX cores), HAL for every FPGA block,
                                                               DMA descriptor chains, flash, auth, OSD, color matrix
```

PCI probe (`capture.c`): device table covers DEV 0x0002…0x0027 (see 02); `pci_set_master`, `pci_iomap(pdev, 0, 0)`
(**BAR0 only**), MSI if `xi_driver_is_support_msi(reg_mem)` and not `disable_msi`, 64-bit DMA mask with 32-bit
fallback, one IRQ → `xi_driver_irq_process_top` + tasklet `xi_driver_irq_process_bottom`. All register I/O is 32-bit
MMIO (`pci_read_reg32/pci_write_reg32`).

## 2. HAL blocks present in the closed lib (symbol families)

| Family | Purpose |
|---|---|
| `xi_device_*` | ID/version/status registers, reconfig trigger, on-board memory size, ref clock |
| `xi_irq_*` | interrupt controller (enable/trigger/raw status bits) |
| `xi_gpio_*` | GPIO block with per-bit interrupts |
| `xi_i2c_master_*` | I2C master (ADV7842 and other front-end chips hang here) |
| `xi_spi_*` + `qspiflash_micron_*` | SPI controller + NOR flash driver (configuration flash) |
| `xi_gspi_*` | second "GSPI" master (register-style SPI devices, chip-select mask) |
| `xi_timestamp_*` | free-running timestamp counter with alarm interrupt |
| `xi_pcie_dma_controller_*`, `xi_pcie_dma_desc_chain_*` | scatter-gather DMA engine (descriptor chains) |
| `xi_pcie_ring_dma_controller_*` | ring-buffer DMA variant |
| `xi_pcie_memory_writer_*` | host→card memory writer (OSD images, EDID?) |
| `video_capture_*` | the capture pipeline: input start/stop, VFS framestores (full + quarter), stripe/partial frame readout, color matrix, OSD, ANC/SMPTE timecode |
| `Reconfig{PLL,CPLL,GTPCPLL,GTPRX,GTXCPLL,GTXRX,RX,GTOutDiv}` | HDMI/SDI transceiver reconfiguration (Xilinx GTP/GTX DRP) |
| `adv7842_*`, `adv7180_*`, `adv761x_*`, `dual_adv761x_*`, `gv7601_*` | front-end chip drivers |
| `ds28e01_*`, `xilinx_dna*` | card authentication |
| `wm8731*`, `cl1026*` | audio codec drivers |
| `pi7c9x2gxxx_*` | PCIe switch (multi-channel cards) |

## 3. BAR0 register blocks (from disassembly; byte offsets)

| Offset | Block | Notes |
|---|---|---|
| 0x004 | hardware version | `xi_device_get_hardware_ver` |
| 0x008 | firmware version / ID | |
| 0x00C | product ID | 0x104 for HDMI |
| 0x010 | channel ID | |
| 0x014 | PCIe device address | |
| 0x018 | PCIe link status (width/gen) | |
| 0x01C | PCIe max payload | |
| 0x020 | device status | |
| 0x024 | **reconfig trigger** | `xi_device_reconfig` — FPGA warm reconfiguration (IPROG); SDK `MWSetPostReconfig` |
| 0x028 | on-board memory size | DRAM framestore |
| 0x02C / 0x030 | VFS framestore: slot count / bytes per full-frame slot | read only (`xi_device_get_vfs_frame_count`, `_full_frame_size`); the full-frame slots start at card address 0, the quarter-frame slots after count × size. Fixed by the bitstream (8 slots on the HDMI card) |
| 0x03C | reference clock frequency | `xi_device_get_ref_clk_freq` |
| 0x040 | IRQ controller | |
| 0x070 | GSPI master | |
| 0x0C0 | **I2C master** | `xi_i2c_master_init(…, 100 kHz=0x186A0)`; cmd regs at +8/+0xC; command word `0xC4000000 \| (devaddr<<8) \| …` |
| 0x140 | GPIO | |
| 0x1C0 | **SPI flash controller** | +0 cfg, +4 init/clock divider (20 MHz), +8 chip select, +0xC data, +0x10 dual-word, +0x14 quad-byte |
| 0x300 | timestamp | |
| video sub-block (base via pointer) | sync meter +0x200, VAD +0x2C0, SDI +0x480, SDI-ANC +0x500, HDMI PHY DRP +0x800, HDMI GPIO +0x840, clock detect +0x8C0, **HDMI-RX core +0xC00**, SDI-RX +0x1000 | |

Video capture block (per channel, from `video_capture_*` decompilation, doc 11 §6): input writer window/pitch regs at
+0x20…+0x78 (H window `(end-1)<<16|start`, per-field V ranges, full-frame pitch = width×4 bytes, quarter-frame pitch),
read pipeline 0 at +0xB4…+0xF4 (H/V scale factors in 1/4096, src/dst sizes, 3×3 colour matrix +0xD4…+0xF4), pipeline 1
at +0x154…+0x194, pixel-format/control word at +0xA0 / +0x140. Sync meter at video block +0x200 (+4 status, +8 frame
duration in ref-clock ticks, +0xC line counts).

Verified block bases (from `_init_devices`): DMA controllers at BAR0+0x280 (ring) / +0x340 / +0x380 / +0x3C0, PCIe
memory writers +0x400 / +0x440, audio capture +0x240, video capture block +0x2000 (control word at +0x20: 0 idle, 0x3 writing; H/V window at +0x24/+0x28/+0x2C).

DMA controller register layouts: §4.

## 4. DMA engines

Sources for this section (2026-11-30): `objdump -dr` of `ProCaptureLib_64.lib` from Linux driver 1.3.4458 and
1.3.4177 (the lib is one relocatable ELF with symbols, so every call and register access is named), cross-checked
between the two versions: all offsets, bit masks and constants below are identical in both. Nothing here was poked on
hardware. Ghidra C of both libs, `nm` and `objdump` output are kept in the WSL container `mwadc-re` (tools/README.md).

### 4.1 The three engine types

| Engine | BAR0 | Driver use |
|---|---|---|
| Ring DMA (`xi_pcie_ring_dma_controller_*`) | +0x280 | **audio only**: callers are `_StartAudioCapture`, `_StopAudioCapture`, the IRQ top half and `_init_devices`, nothing else |
| Scatter-gather DMA (`xi_pcie_dma_controller_*` + `xi_pcie_dma_desc_chain_*`) | +0x340, +0x380 (+0x3C0) | video readout card → host, one transfer per request (`xi_driver_sg_get_frame`); the first two form a 2-entry resource pool (one per in-flight request), +0x3C0 goes with the host → card path (`xi_driver_sg_put_frame`) |
| PCIe memory writers (`xi_pcie_memory_writer_*`) | +0x400, +0x440 | interrupt clear only in the host driver; host → card uploads (OSD) |

Top-level IRQ status bits (IRQ controller +0x40, `xi_driver_irq_process_top`): 0x01 I2C master, 0x10 audio capture
stop, **0x20 ring DMA block done**, **0x40 video capture** (frame/field/stripe events, detail in
`video_capture_GetIntRawStatus`), **0x80 / 0x100 SG DMA +0x340 / +0x380 done**, 0x200 timestamp alarm, 0x400 SG DMA
+0x3C0, 0x800 / 0x1000 memory writers, 0x2000/0x4000/0x8000/0x8/0x40000 front-end chip interrupts, 0x80000 SDI ANC.

### 4.2 Ring DMA controller (BAR0+0x280)

| Reg | Access | Meaning |
|---|---|---|
| +0x04 | W | control: 1 = run, 0 = stop |
| +0x08 | R | status: bit 0 busy, bit 1 IRQ pending, bits 8–15 index of the block written last |
| +0x08 | W | 2 = clear IRQ |
| +0x0C | W | `(block_bytes << 8) \| (blocks − 1)`: block size multiple of 4, up to 256 blocks |
| +0x10 / +0x14 | W | ring base, physical address low / high |

Programming (`_StartAudioCapture`): one **physically contiguous** coherent buffer (`os_contig_dma_alloc`), 32 blocks of
0x1810 = 6160 bytes (16-byte header + 192 sample frames × 8 channels × 4 bytes), base and geometry written, run = 1,
then the audio capture block (+0x240) is started. The card then writes block after block around the ring on its own
and raises IRQ 0x20 per block; the top half clears it and stores the block index for the ALSA side. No descriptors, no
per-block host action: this is exactly the "card keeps writing into a host ring" behaviour, but its data source is the
audio capture FIFO, hard-wired in the bitstream. Nothing in the lib connects it to video, and 256 × 16 MB would be
the most it could address in any case.

### 4.3 Scatter-gather DMA controller (BAR0+0x340 / +0x380 / +0x3C0)

| Reg | Access | Meaning |
|---|---|---|
| +0x04 | W | control: bit 0 enable, bit 2 option (set by `enable(…, flag)`) |
| +0x08 | R | status: bit 0 busy (disable polls it), bits 1–7 IRQ / CPLD-tag-valid / IRQ-tag-valid / … flags |
| +0x08 | W | 2 = clear IRQ, 4 = clear CPLD tag valid, 0x10 = clear IRQ tag valid |
| +0x0C | R | max transfer size (0 → driver assumes 8 MB) |
| +0x0C / +0x10 / +0x14 | W | chain start: descriptor table physical address high / low, number of items — the write to +0x14 starts it |
| +0x18 / +0x1C | R | CPLD tag / IRQ tag |

Descriptor table: one physically contiguous host buffer (`os_contig_dma_alloc`, 16 bytes per item):

| Word | Content |
|---|---|
| 0, 1 | host address low / high (one host scatter-gather segment of one line) |
| 2 | per-item parameter from the chain builder; bit 31 set on the last item |
| 3 | bits 0–26 length (≤ 128 MB); flags 0x40000000 / 0x20000000 / 0x10000000 per item (first-of-line / end-of-line style markers, exact meaning unverified); last item gets 0x50000000 (end + IRQ) |

`xi_pcie_dma_desc_chain_set_num_items(chain, n, link)` can also write a **link item** as item n−1: address = the
table's own physical base, word 3 = `0x80000000 | n`. That looks like a hardware "jump to descriptor table" feature,
which could make a chain circular. The driver never uses it: the only caller (`_set_image_endtag_end_irq`) passes
`link = 0`. Whether the engine honours it is unknown.

### 4.4 How a video frame reaches the host

`xi_driver_sg_get_frame` (called from the per-channel worker thread, once per SDK/V4L2 request):

1. take an SG engine from the 2-entry pool, enable it;
2. `xi_pcie_dma_desc_chain_build`: one or more items per output line, over the caller's pinned host pages, for the
   requested FourCC / pitch / window;
3. `xfer_chain`: the engine is armed and waits for data;
4. `_vpp_begin_get_frame` → `video_capture_StartVideoPipeline` (scaler factors, sizes, colour matrix, pixel format,
   control word at video block +0xA0/+0x140) and `video_capture_ReadFrame` / `ReadField` / `ReadImage`: **source
   framestore address** (slot index × slot size + window offset) to +0xA8, source pitch to +0xAC,
   `(lines − 1) << 16 | bytes per line` (+ bit 31) to +0xB0, then **1 to +0xA4 = go** (pipeline 1: +0x148/+0x14C/
   +0x150/+0x144). The read pipeline pulls the slot out of the card's DRAM, through scaler/CSC, into the armed SG
   engine;
5. wait for the SG-done IRQ (0x80/0x100), `StopVideoPipeline`, disable the engine, free it.

Stripe ("low latency") mode is the same thing in pieces: `_WaitForStripeDone` enables the stripe interrupt, waits for
the input writer to report N lines (stripe status at video block +0x48: bits 0–15 lines written, bits 16–23 slot, bit
31 valid, read-only), then the host kicks a readout of those lines. The input writer itself cycles through the 8
framestore slots on its own; the readout side has no auto-advance, no "next slot" mode, and no trigger from the writer.
**Every frame or stripe that leaves the card is started by a host register write** (source address + go).

### 4.5 Verdict: can the card stream video into a host ring by itself?

**No, not with the stock bitstream.** The one engine that loops on its own (ring DMA) is wired to audio. Video
readout is a one-shot pipeline the host must kick per frame or stripe; the SG engine's possible link item could make
the *destination* circular, but there would still be nothing to start the next *source* read.

What is possible is the next best thing: a driver we own does the kick from the interrupt. Frame-done (IRQ 0x40) →
write source address + go and arm a chain pointing at the next slot of a large host ring (hundreds of MB to GB) → SG
done (0x80) → advance. That is a few register writes per frame with microseconds of latency, independent of the
reader/writer threads, so the stall budget becomes the host ring's size instead of 7 framestore periods (e.g. 1 GB of
RG10 at 100 MSPS ≈ 2.5 s instead of 0.28 s).

**Windows: not without our own kernel driver.** User mode has no physical addresses and no interrupts; the stock
driver's interfaces are per request (doc 11 §4: queued reads already get the most out of them). A KMDF driver would
replace `MWProCapture.sys` for the card and needs test-signing mode or an attestation-signed (EV certificate) build.

**Linux: yes, the card can be owned by our code**, two ways:

- **VFIO (preferred).** Bind the card to `vfio-pci`; a user-space process maps BAR0, gets MSI as an eventfd and maps
  its DMA buffers through the IOMMU. No kernel code, DMA confined by the IOMMU, a crash only ends the process. Needs
  VT-d/AMD-Vi enabled and the card alone in its IOMMU group (single-channel cards are plain endpoints; multi-channel
  cards sit behind a PCIe switch). The kick then runs in a user thread woken by the eventfd: it does almost no work and
  can be SCHED_FIFO and mlocked, so stalls shrink a lot, but are not zero.
- **Kernel module (cxadc-style).** IRQ-level kick, no IOMMU requirement, but a DMA mistake can corrupt host memory and
  a bug can hang the machine.

Either way the stock driver must be unbound: two drivers on one function is impossible, and its unload stops the
input writer and front-end (`_deinit_devices` → `video_capture_Deinitialize`, `xi_front_end_Destroy`; it reloads the
FPGA only if post-reconfig was requested). So our driver has to bring the card up itself.

Side finding: the Linux stock driver already accepts `MWCAP_VIDEO_MEMORY_TYPE_PHYSICAL` buffers (`mw-dma-phy.c`: the
caller's number is used as a bus address unchecked). That lets a Linux process capture into any physical memory, but
it is still one request per frame, so it does not help here.

### 4.6 Fragility

- **Firmware / driver versions.** Register layout and descriptor format are identical in Linux drivers 4177 and 4458.
  The bitstream is fixed per card (product 0x104, firmware 0x10022 here); a newer firmware could move things, so the
  driver should check the product and firmware ID registers (§3) and refuse unknown combinations.
- **Unknowns that need hardware experiments**: the exact descriptor flag meanings, word 2's role, whether the link item
  works, and the input writer bring-up (`video_capture_StartInput`, front-end power/GPIO, clock detect) without the
  lib. A wrong source address or length makes the card write wrong data, not wrong memory; a wrong descriptor
  writes to the wrong host memory (contained by the IOMMU under VFIO, not under a module).
- **Conflict with the stock driver.** None once it is unbound (blacklist it or unbind per device); rebinding it
  re-initialises the card. Running both at once (e.g. stock driver bound and our code poking BAR0 through
  `resource0`) is not workable: the stock IRQ handler would clear our SG interrupts and its resource pool would hand
  out the same engines.
- **System hangs.** PCIe reads of a card in a bad state normally return all-ones (a platform with fatal AER handling
  may still reset the machine); the dangerous cases are a
  DMA engine left running over freed memory (always disable and poll busy before freeing, as `xi_pcie_dma_controller_
  disable` does) and an IRQ storm (mask at the IRQ controller on errors). The FPGA can always be reset by
  `xi_device_reconfig` (BAR0+0x24) or a power cycle.

### 4.7 Effort estimate (Linux, VFIO)

| Piece | Effort | State of knowledge |
|---|---|---|
| PCI/VFIO plumbing, IRQ controller, MSI | 2–3 days | standard |
| I2C master + ADV7842 bring-up (init table + raw recipe) | 3–5 days | register formats known (§3, doc 11); no fake-STDI trick needed, since we program the FPGA window directly |
| Card bring-up without the lib: `_init_devices`, front-end power/GPIO, input writer (`StartInput`), framestore | 1–2 weeks | partly decompiled (doc 11 §6); the main risk |
| Readout pipeline + SG chains + IRQ-driven ring | 1 week | registers known (§4.3–4.4) |
| mwadc Linux backend (mwadc is Windows-only today) on top of the ring | 1–2 weeks | |

About **4–7 weeks** to a working prototype, with the card bring-up as the uncertain part. A kernel module would cost
about the same plus kernel-API upkeep; a Windows KMDF driver more (signing, WDF plumbing) for the same hardware logic.
Before committing to it, cheaper ways to stay within today's 7-period budget remain: Y16 or RGB24 where they fit
(doc 11 §4), lower sample rates, a reader thread kept free of other work.

Pixel formats the stock firmware can DMA (from the Windows driver FourCC table / release notes): NV12, NV21, YV12,
I420, YV16, I422, NV16, NV61, AYUV, RGB/RGBA/ARGB/ABGR/BGR, P010, P210 (10-bit, firmware ≥2.27); the raw paths used
by mwadc are in doc 11.
