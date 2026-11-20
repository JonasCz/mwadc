# 06 — Linux driver structure and FPGA register map (stock firmware)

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
| 0x02C / 0x030 | VFS buffer base addresses | |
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
memory writers +0x400 / +0x440, audio capture +0x240, video capture block +0x2000 (full map in doc 11 §16.1).

DMA controller registers were located relative to the SPI block in the disassembly (+0xC/+0x10/+0x14 "controller
regs") — exact base to be confirmed.

## 4. DMA engine

- Descriptor-chain scatter-gather. Host-side list element (`public/mw-sg.h`, packed):
  `struct { u64 address; unsigned long length; }`.
- Device descriptor items: 64-bit address + a 32-bit word with a **27-bit length** (`& 0x7FFFFFF`, ≤128 MB) and flag
  bits `0x40000000 / 0x20000000 / 0x10000000` (end-of-frame / IRQ / last — assignment from context, unverified).
- `xi_pcie_dma_controller_get_max_transfer_size` default 0x800000 (8 MB). `xfer_chain` kicks a chain; completion via
  IRQ tag (`GetIRQTag`, `GetCPLDTag`).
- Video is delivered as whole frames or "stripes" (partial-frame interrupts, `EnableStripeInterrupts` in the Windows
  driver), from the FPGA's VFS framestores into locked user pages (`v4l2-sg-buf.c`, `mw-dma-user.c`).
- Pixel formats the stock firmware can DMA (from the Windows driver FourCC table / release notes): NV12, NV21, YV12, I420,
  YV16, I422, NV16, NV61, AYUV, RGB/RGBA/ARGB/ABGR/BGR, P010, P210 (10-bit, firmware ≥2.27). **No 12-bit, no raw.**

## 5. Why none of this is reused in the custom design

(For using the stock pipeline *as is* to carry raw samples, see doc 11.)

The pipeline is HDMI/SDI-centric and closed; its DMA descriptor format could be mimicked so that the stock driver
would carry raw samples, but a from-scratch design with its own PCI ID and an open DMA core (XDMA or litepcie) is
simpler, fully documented, and avoids the authentication checks. What *is* reused: knowledge of which on-board
peripherals exist and how they are wired (I2C master → ADV7842, SPI → flash, I2S → codec), and the BAR0+0x24-style
"reconfig" idea (a custom design should also expose an IPROG trigger so re-flash + reload needs no power cycle).
