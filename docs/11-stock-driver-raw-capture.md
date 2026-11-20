# 11 — Raw ADC capture through the stock Magewell driver and firmware

Question: can raw ADV7842 ADC samples be pulled out of the card with Magewell's own driver and bitstream (no custom
FPGA design)? The idea is to put the ADV7842 into a raw/free-running mode, let the stock FPGA write the samples into
its framestore, read them back through the normal capture path, and turn off every processing step on the way.

Sources: full Ghidra 12.2 decompilation of `ProCaptureLib_64.lib` (driver 1.3.4458; all 1168 functions), the GPL
shim sources, SDK 3.3.1 headers and `libMWCapture.a` symbols, the Windows driver strings, ADI UG-214. Function names
below are the lib's own symbol names. Status labels: **verified** = read directly in decompiled code or headers;
**inferred** = follows from code but depends on FPGA behaviour we cannot see; **untested** = needs hardware.

## 1. Short answer

**Yes: verified on hardware 2026-11-19 (Windows, driver 1.3.0.4076).** Route E (§19) gives donor-free, patch-free,
gapless 3 × 10-bit capture at 40 MSPS (up to 100 MSPS for three channels, 160 MSPS for one), frames up to 2048×2048.
Results in doc 09 ("Hardware log") and doc 12 §4.5. The rest of this section is the pre-hardware analysis; the routes
that need a donor or a patch (A, B, D) were not needed and not tested.

- Data path: ADV7842 CP → 36-bit SDR bus → FPGA framestore (4 bytes per pixel, so very likely 10 bits per channel)
  → DMA through a 3×3 colour matrix and scaler. At native size with matching colour spaces, the matrix is identity
  and the scaler is skipped. **Best case: 3 synchronous channels at 10 bits, up to 166 MHz pixel rate (driver limit),
  2048 samples per line, 2160 lines per frame.**
- The lib never touches the registers that make the ADV7842 "raw" (`CP_FORCE_FREERUN`, `CP_DEF_COL_AUTO`,
  `DPP_BYPASS_EN`, AA filters, manual clamp). Once set through the I2C diagnostic ioctl, they stay set.
- **Hidden read path:** if the SDK capture call is given an explicit framestore slot index (≥ 0) instead of the
  "newest/next" constants, the lib skips the "No signal / Locking / Unsupported" placeholder images and copies
  whatever the FPGA wrote (§5).
- **Main obstacle on the Pro Capture HDMI:** the lib only starts the FPGA input writer when its own signal detector
  reports LOCKING or LOCKED. On this card the analog inputs it offers are Component, Y/C and CVBS. For Component, the
  detector uses the ADV7842 STDI (input sync measurement), which needs a **real sync signal on an input**. The one
  path that would accept a free-running ADV7842 with nothing connected (VGA + FPGA sync meter, §4) is not offered on
  the HDMI card.
- Three workable routes follow (§7):
  - **B, unmodified driver:** a sync donor (any stable video signal) on the Component Y jack, RF on the CVBS jack.
  - **A, a 4-byte data patch** to the closed lib before the DKMS build: exposes VGA on the HDMI card, so no external
    signal is needed.
  - **A on an AIO card:** VGA is offered there out of the box.
- **Lock donors (§14):** no software-only way to satisfy the lock check was found. The cleanest donor is **any
  HDMI source** (route D): the lib locks on HDMI, then the ADV7842's processing path is switched to the ADCs over
  I2C, while the HDMI receiver keeps running in "simultaneous mode" and keeps the lib locked. All three ADCs stay
  free for RF. An analog sync on Component Y (route B) also works; a sound card can generate one, marginally.
- **Gaps (§15–16):** routes A and B can be gapless, because the custom timing allows a window covering the whole
  line and frame. Route D (HDMI) loses hsync+back-porch per line unless the FPGA window registers are overridden.
  The driver's own code documents those registers, and the window override and "prime and hold" (donor only at
  start-up) are spelled out in §16.
- **Pre-setting the frame size / donor-free at full rate (§17):** the 720×480 default template cannot be
  enlarged through the SDK or any setting — `StartInput` (the only writer) runs only on detection, and the reader
  clamps the source to the context size. The donor-free, any-geometry, full-rate path is **route A** (free-run VGA +
  sync meter + custom timing), which needs the VGA input-list patch. Without any patch, a one-time prime holds for
  the driver session (the master template survives signal loss), and never-any-donor replay is fixed at 720×480.
- **Windows (§11):** the Windows driver contains the same core. Route B works there **with no driver change**: the
  private settings are registry values, and I2C access is a hidden KS property. Route A on Windows means modifying a
  signed `.sys`, which needs test-signing mode (Secure Boot off).
- **Three channels (§12):** all three channels are sampled at the same rate. On the HDMI card's PCIe Gen2 ×1 link,
  expect about 80–100 MSPS per channel with RGB10 (40–64 MSPS is comfortable).
- **12 bits (§13):** possible in principle for **one** channel, by bit-reversing the ADV7842 output bus and
  sampling the same input on two ADCs. With ~10.2 effective bits (63–64 dB SNR) the gain is small.

## 2. Which front-end runs the Pro Capture HDMI (verified)

`_get_device_caps`: product ID `0x104` → front-end type 2 → `xi_front_end_hdmi_create`. That creates the generic
`adv7842` front-end and wraps it with the codec and a restricted input list:

| Front-end | Input sources (`MWCAP_INPUT_SOURCE` = type<<8) |
|---|---|
| `adv7842` (inner, all ADV7842 cards) | HDMI 0x100, **VGA 0x200**, Component 0x800, Y/C 0x2000, CVBS 0x1000 |
| `hdmi` wrapper (**Pro Capture HDMI, 0x104**) | HDMI 0x100, Component 0x800, Y/C 0x2000, CVBS 0x1000 — **no VGA** |
| `aio` wrapper (Pro Capture AIO, 0x102) | DVI 0x400, HDMI, VGA, Component, Y/C, CVBS |
| `dvi` wrapper (0x103) | HDMI, VGA |

Every path that selects an input (`MWSetVideoInputSource` ioctl → `house_keeping_thread_proc` →
`hdmi_SetVideoInputSource`) checks this list. VGA cannot be selected on the HDMI card without a patch (§7 route A).

Implication for the hardware docs: the HDMI card's analog breakout is Component / S-video / CVBS. Its VGA HS/VS pins
are probably not wired.

## 3. What the lib writes to the ADV7842 (verified)

I2C addresses are 8-bit and match the ADI defaults (init table `g_regItemsInit`, 75 writes): IO 0x40, CP 0x44,
AFE 0x4C, SDP 0x90, SDP_IO 0x94, AVLINK 0x84, CEC 0x80, INFOFRAME 0x7C, REPEATER 0x64, EDID 0x6C, HDMI 0x68,
VDP 0x48. Selected init writes:

| Reg | Value | Meaning |
|---|---|---|
| IO 0x03 | 0x42 | `OP_FORMAT_SEL` = **36-bit 4:4:4 SDR mode 0**: all 12 bits per channel go to the FPGA |
| IO 0x05 | 0x28 | **`DATA_BLANK_EN=1`**: data is blanked during H/V blanking (clear bit 3 to keep samples) |
| IO 0x01 | 0x86 | `ADC_HDMI_SIMULT_MODE=1`, PRIM_MODE=6 (default HDMI) |
| IO 0x19 | 0x83 | LLC DLL enabled, phase 3 |
| CP 0xBA | 0x01 | `HDMI_FRUN_EN` |
| AFE 0x16 | from `m_dwVideoSyncSliceLevel` | sync slicer level, written once at create |

Per input type (`_SetInputType`):

| Input | IO 0x00 / 0x01 | AFE 0x02 / 0x03 / 0x04 (ADC routing) | AFE 0x15 (sync slicer source) | CP |
|---|---|---|---|---|
| VGA (2) | 0x07 / 0x82 (graphics) | 0xC0 / 0x12 / 0x30 → ADC0=Ain1, ADC1=Ain2, ADC2=Ain3 | 0x15 (EMB1=SYNC1) | 0x3E=0x04, 0x6C=0x10 (auto clamp), 0x73–0x76 manual gain (A=0x320, B=C=0x190), 0x77=0xC0 (`CP_PREC` = 12 bit), 0x85=0x03 |
| Component (8) | 0x07 / 0x82 | 0xC0 / 0x45 / 0x60 → ADC0=Ain4, ADC1=Ain5, ADC2=Ain6 | 0x45 (EMB1=SYNC2) | same as VGA, 0x85=0x1B |
| CVBS (0x10) | 0x01 / 0x80 (SDP) | 0x80 / 0xB0 → ADC0=Ain11 | — | SDP setup |
| Y/C (0x20) | 0x09 / 0x80 (SDP) | 0x86 / 0xA0 / 0xC0 → ADC0=Ain10, ADC2=Ain12 | — | SDP setup |

This answers Q4 (doc 09) from the driver side: Component Y/Pb/Pr = Ain4/5/6, CVBS = Ain11, S-video Y = Ain10,
C = Ain12 (assuming the PCB matches the lib).

What the lib **re-writes at run time** (all from `_DetectSignalStatus`, `_GetCPSignalStatus`,
`_SetAutoGraphics.part.25`, triggered by a change in measured sync):

- IO 0x16/0x17 (`PLL_DIV_MAN_EN=1`, `PLL_DIV_RATIO` = cxTotal of the matched timing)
- CP 0x8F/0x90 (`CH1_FR_LL` = frame duration × 28.636 MHz / lines, i.e. the measured line length in crystal clocks)
- CP 0xAB/0xAC (line count), CP 0x91 (interlaced)
- CP 0xC3 (0x39/0x33) and CP 0xC8 (clamp position from the timing). Neither is in UG-214. UG-206 documents CP 0xC8 as
  `CP_DFC_POS_START[7:0]` (digital fine clamp window start); CP 0xC3 is "CP coast control" per mainline Linux (doc 12 §4.1).
- AFE 0x15 (sync filters), AFE 0xC8 (sampling phase, only if auto-phase is on)
- Everything in `_SetInputType`, again, whenever the input source changes

**Never written by the lib:** CP 0xBF (`CP_FORCE_FREERUN`, `CP_DEF_COL_AUTO`), CP 0xBD (`DPP_BYPASS_EN`), CP 0x69
(CSC), AFE 0x05 (AA filters), CP 0x6D–0x70 (manual clamp values), and AFE 0x02–0x04 after the input is selected. A
user override through the I2C ioctl therefore persists until the next input change.

## 4. How the lib decides "signal present" for analog inputs (verified)

`_DetectSignalStatus` runs from the housekeeping thread every 50–100 ms. For VGA and Component it calls
`_GetCPSignalStatus(fe, status, use_sync_meter)`:

- **VGA:** `use_sync_meter = parameter.m_bEnableHPSyncMeter` (struct offset 0x118). This is set by the *private*
  ioctl `MWCAP_IOCTL_SET_ENABLE_HD_SYNC_METER` (`0x80015006`, one byte; the header encodes it as `_IOR`, use it
  as-is).
- **Component:** `use_sync_meter = 0` (hard-coded).

When the FPGA sync meter is used and its status bit 0 is set (BAR0 video block +0x200, `+4` status, `+8` frame
duration in ref-clock ticks, `+0xC` line counts), the measurements come from the **FPGA's view of the ADV7842 HS/VS
outputs**. A force-free-running CP produces those by itself. **This is the one path to a "valid signal" with nothing
connected (inferred; the sync meter's input is not visible in software).**

Otherwise the ADV7842 STDI is used: CP 0xB1[7] `CH1_STDI_DVALID` must be 1. STDI measures sync arriving at a SYNC
pin or HS/VS input, not the free-run generator, so a free-running CP with no input stays at "no signal".

Next, the measured timing must match a table timing or a user **custom timing** (`_IsSupportedCustomVideoTiming`):

- same sync type (1 = HS/VS for the sync-meter path) and interlace flag
- `wVSyncLineCount` and `wFrameLineCount` within ±1
- `dwFrameDuration` within `m_dwFrameDurationChangeThreshold` (private ioctl `SET_FRAME_DURATION_CHANGE_THRESHOLD`)
- `cxTotal < 4096`, `x + cx ≤ cxTotal`, `y + cy ≤ frame lines`
- `cxTotal × lines / duration < 166 MHz`

The lib then sets PLL_DIV = cxTotal, which makes **the custom timing's `cxTotal` the sample-rate control**:
F_LLC = cxTotal × line rate.

Resulting state (`MWCAP_VIDEO_SIGNAL_STATE`): 1 = UNSUPPORTED if no timing matches or the active area exceeds the
card's limits (2048 × 2160 for this card); otherwise 3 = LOCKED if IO 0x42[2] (`CP_LOCK_RAW`) is set, else
2 = LOCKING.

`xi_front_end_SetVideoSignalStatus` sets "capture enabled" when state > 1, and the housekeeping thread then calls
`video_capture_StartInput`. **LOCKING is enough for the FPGA to write frames**, so `CP_LOCK_RAW` behaviour in
free-run does not matter.

## 5. Reading the framestore without placeholder images (verified)

`xi_mwcap_thread_proc` → `_GetCaptureFrameID(iFrame, &show_status)` sets `show_status = 1` only for
`iFrame ∈ {-1,-2,-3,-4}` (`MWCAP_VIDEO_FRAME_ID_NEWEST_BUFFERED`, `…_NEWEST_BUFFERING`, `…_NEXT_BUFFERED`,
`…_NEXT_BUFFERING`). In `_vpp_begin_get_frame`, `show_status` makes the lib DMA the NoSignal / Unsupported / Locking
PNG instead of the framestore, based on the current signal state.

**With an explicit slot index (`0 … cMaxFrames-1`) the status image is never substituted.** The DMA reads the
framestore slot as it is. Get the slot from `MWGetVideoBufferInfo().iNewestBuffered` (or `MWGetVideoFrameInfo`) and
pass it to `MWCaptureVideoFrameToVirtualAddress(Ex)`.

The V4L2 path always passes `show_status = true` (`v4l2.c`), so use the SDK or the raw `'X'` ioctls, not V4L2.

## 6. What the FPGA does to the samples (verified register writes; FPGA behaviour inferred)

- **Input writer** (`video_capture_StartInput`, per-channel regs at BAR0 video block +0x20…0x78): the H window is
  set as [x, x+cx) with start and end rounded to a fixed pixel granularity. The V window comes from y/cy per field.
  The full-frame pitch is **cx × 4 bytes**, the quarter-size preview is (cx/2) × 4. The minimum window is 64 × 64.
  The writer counts from the ADV7842 syncs, not from DE (it is programmed in pixel positions from the timing).
- **Read/DMA pipeline** (`video_capture_StartVideoPipeline`, regs +0xB4…+0xF4 for pipe 0):
  - Scaler ratio = dst/src in 1/4096 steps. The extra scaler registers (+0xCC/+0xD0) are only written when
    sizes differ, so capture at **exactly cx × cy**.
  - 3×3 colour matrix plus offsets, 10-bit precision (`video_capture_UpdateColorMatrix` →
    `csc_set_conversion` + contrast/brightness/saturation/hue). With input colour format = output colour format,
    both full range, and default proc-amp values, it should be identity.
  - Then pixel-format packing (`video_capture_GetPixelFormat`).
- Deinterlacing only applies to interlaced timings. Use a progressive custom timing.
- Useful output formats:
  - `MWFOURCC_Y16` (`'Y16 '`): single channel A, 16-bit container, about 10 significant bits.
  - `MWFOURCC_RGB10` / `BGR10`: three channels, 10 bits each, 4 bytes per pixel.
  - `P210`: 10-bit Y plus 4:2:2 chroma (B/C subsampled, avoid).

  Packing measured on hardware: RG10 = 2:10:10:10 (bits 31:30 = 1, ADC0 in 10–19, ADC1 in 20–29, ADC2 in 0–9);
  Y16 = ADC0, 10 bits MSB-aligned. Pb/Pr arrive with 2× scale and the LSB always 0 (doc 12 §4.5).
- 12 → 10 bit: the ADV7842 sends 12 bits. The 4-byte framestore pixel and 10-bit-maximum output formats mean
  **10 bits per channel is the ceiling** of the stock firmware.

Bandwidth: Y16 at 40 MSPS = 80 MB/s, RGB10 at 40 MSPS = 160 MB/s. Both fit the Gen2 ×1 link.

## 7. Recipes

Common register set, written via `MWCAP_IOCTL_SET_I2C_REGISTER_ID` after the input is selected and the timing
matched (8-bit addresses, see doc 07):

```
IO  0x05 = 0x20           DATA_BLANK_EN=0: real samples during H/V blanking (was 0x28)
CP  0xBF = 0x01           CP_FORCE_FREERUN=1, CP_DEF_COL_AUTO=0
CP  0xBD |= 0x10          DPP_BYPASS_EN
AFE 0x05 = 0x00 or AA     anti-alias filter off, or set to the wanted band (doc 03 §2)
AFE 0x03 = 0xB?           ADC0 ← Ain11 (CVBS jack carrying the RF); ADC1/ADC2 as needed (Ain10/Ain12 = S-video pins)
CP  0x6C..0x70            CLMP_A_MAN / CLMP_BC_MAN / CLMP_FREEZE + mid-scale values (doc 03 §4)
CP  0x73..0x76            GAIN_MAN gains, 2.8 fixed point (0x100 = 1.0). The lib leaves A=0x320 (×3.125) and
                          B=C=0x190 (×1.56), which multiplies the ADC codes and makes the low bits interpolated rather
                          than measured. Set 0x100 and match the RF level to the 1.1 V p-p ADC range in analog instead.
                          (Caveat, doc 12 §4.1: ADI recommends 0x320 for full-range output, so whether
                          unity uses the whole code range must be measured.)
```

SDK settings:

- `MWSetInputSourceScan(FALSE)`
- `MWSetVideoAutoHAlign(FALSE)`
- `MWSetVideoSamplingPhaseAutoAdjust(FALSE)`
- `MWSetVideoInputColorFormat(YUV601)` and `MWSetVideoInputQuantizationRange(FULL)` for Y16 capture of channel A,
  or `RGB` + `FULL` for RGB10
- capture with `MWCaptureVideoFrameToVirtualAddressEx`:
  - an explicit slot index
  - cx/cy equal to the timing
  - no source/destination rects
  - contrast/brightness/saturation/hue left at defaults
  - the same colour format and full quantization on the output side

### Route B — unmodified driver, with a sync donor (no patch, needs an extra signal)

1. Select **Component**. Feed any stable video signal with sync into the **Component Y** jack. The lib's component
   setup takes STDI sync from SYNC2 (AFE 0x15=0x45), which in ADI's reference wiring is the Y/G line. The sync
   slicer pins are separate from the ADC data mux.
2. Wait for state ≥ LOCKING. Read the measured timing with `MWGetInputSpecificStatus` →
   `vgaComponentStatus.syncInfo`.
3. `MWSetCustomVideoTiming` with that `syncInfo` and with `cxTotal` = wanted sample rate / line rate, `x=0`, `y=0`,
   `cx = min(cxTotal, 2048)`, `cy` = frame lines. The lib then sets PLL_DIV = cxTotal itself.
4. Apply the common register set: re-route ADC0 to the CVBS jack, then optionally force free-run.
   - With free-run, the CP free-runs from the 28.636 MHz crystal with `CH1_FR_LL` taken from the donor's line
     period. The sample clock is then crystal-derived, while STDI keeps seeing the donor, so the lib stays happy.
   - Without free-run, sampling is line-locked to the donor, which is also fine if the donor is a stable generator.
5. Capture with explicit slot indices.

Choose the donor's line rate so cxTotal ≤ 2048 for gapless capture:

- 15.734 kHz (480i): 40 MSPS needs cxTotal ≈ 2542, so cx is capped at 2048 and each line has a ~20 % gap.
- **31.47 kHz** (480p / VGA-rate sync-on-Y): 40 MSPS → cxTotal ≈ 1271, 64 MSPS → ≈ 2034. Both gapless if the FPGA
  accepts x=0 and cx=cxTotal.

### Route A — no external signal: VGA mode with the FPGA sync meter

1. **HDMI card only:** patch the `hdmi` input list in the closed lib before building the module. Replace the Y/C
   entry with VGA. The 16-byte pattern `00 01 00 00 00 08 00 00 00 20 00 00 00 10 00 00` occurs once per lib:

   | File | Pattern offset | Change |
   |---|---|---|
   | `ProCaptureLib_64.lib` | 0x40470 | bytes at 0x40478: `00 20` → `00 02` |
   | `ProCaptureLib_64-ibt-rethunk.lib` | 0x7B428 | bytes at 0x7B430 |
   | `ProCaptureLib_32.lib` | 0x3D654 | bytes at 0x3D65C |

   This is plain read-only data, with no relocation or code change. The AIO card needs no patch.

   "VGA" here only sets which detection logic the lib runs. The ADC input mux (AFE 0x02–0x04) stays under our
   control, so the RF can be on **any** physical jack: CVBS = Ain11, S-video Y/C = Ain10/Ain12, Component =
   Ain4/5/6. That gives up to three RF inputs on three jacks, one per ADC. The VGA pins Ain1–3 are probably not wired
   on the HDMI card. The jacks differ in termination and coupling networks, so check each one's frequency response.
2. `MWSetVideoInputSource(VGA)`, then `ioctl(fd, 0x80015006, &(u8){1})` (enable HD sync meter).
3. Apply the common register set, plus free-run timing: `CH1_FR_LL` (CP 0x8F/0x90), line count (CP 0xAB/0xAC), and
   PLL_DIV (IO 0x16/0x17). Example: LL = 1024 crystal clocks → 27.965 kHz lines; 525 lines → 53.3 Hz frames.
4. Wait for the lib to report the sync-meter timing (state UNSUPPORTED is expected at first). Read `syncInfo`, then
   `MWSetCustomVideoTiming` with:
   - that `syncInfo`
   - `cxTotal` = sample rate / line rate (e.g. 1440 → 40.27 MHz)
   - `x=0`, `y=0`, `cx=cxTotal`, `cy=lines`

   The lib now matches, reaches ≥ LOCKING, starts the input writer, and re-writes PLL_DIV/`CH1_FR_LL` with the same
   values. Raise the frame-duration threshold if it hunts by ±1 line-length step.
5. Capture with explicit slot indices.

## 8. Limits and risks

| # | Item | Status |
|---|---|---|
| R1 | Does the FPGA sync meter see the free-running ADV7842 HS/VS (route A)? | untested, likely (it measures the ADV7842 output bus on this card) |
| R2 | Does the input writer accept x=0, cx=cxTotal, y=0, cy=vtotal (gapless)? Granularity of x/cx? | **verified gapless** (route E + stored custom timing; 636, 720, 1408, 2048 wide); granularity not explored |
| R3 | Framestore is 10 bits per channel (4 bytes/pixel inferred from pitch and output formats) | **verified** (RG10 2:10:10:10; Pb/Pr effectively 9 bits, doc 12 §4.5) |
| R4 | Colour matrix is bit-exact identity for RGB→RGB / YUV→Y at full range | Y consistent with identity; Pb/Pr 2× and LSB lost (Q16, Q38) |
| R5 | Frames must be read before the framestore wraps (`cMaxFrames` slots). Dropped frames show as gaps in `MWGetVideoFrameInfo` timestamps/IDs. | design |
| R6 | Lib re-writes PLL/free-run registers on every sync-info change and on input change; input scan must stay off | verified |
| R7 | Free-run clamp behaviour on continuous RF (doc 03 §5) | **measured with kHz tones** (doc 12 §4.5): Y bottom clamp clean, Pb/Pr mid clamp disturbs, clamp off clean. RF/MHz untested (Q33) |
| R8 | Route A patch must be redone for every driver version; the pattern search makes that mechanical | verified for 1.3.4458 |
| R9 | CP 0xC3 / CP 0xC8 / AFE 0xC8 are registers the lib writes that UG-214 omits | resolved: CP 0xC8 = digital clamp window start (UG-206), CP 0xC3 = CP coast control (Linux/ADI recommendations), AFE 0xC8 = sampling phase (`DLL_PHASE`) |

## 9. Private ioctls (`'P'`, `mw-procapture-extension-private.h`; codes verified in `mw_stream_ioctl`)

| ioctl | code | arg |
|---|---|---|
| `GET/SET_ENABLE_HD_SYNC_METER` | 0x80015005 / 0x80015006 | u8 bool |
| `GET/SET_FRAME_DURATION_CHANGE_THRESHOLD` | 0x80045007 / 0x40045008 | u32 (100 ns units) |
| `GET/SET_VIDEO_SYNC_SLICE_LEVEL` | 0x80045009 / 0x4004500A | u32 |
| `SET_INPUT_SOUCE_SCAN_PERIOD` | 0x4004500C | u32 |
| `GET_I2C_REGISTER` | **0xC0125016** | packed `{int ch; u8 dev8; u8 reg; int size; u8 *data}` (18 bytes) |
| `SET_I2C_REGISTER` | **0x40125017** | same |
| `GET/SET_GSPI_REGISTER` | 0xC0085018 / 0x40085019 | `{u32 cs; u16 reg; u16 data}` |

## 10. Reproducing the analysis

The tools are in `tools/re/` (see `tools/README.md`):

1. Ghidra 12.2 headless in an arm64 Linux VM (OrbStack). The release ships no `linux_arm_64` decompiler, so build it
   in `Ghidra/Features/Decompiler/src/decompile/cpp`:
   ```
   make ghidra_opt sleigh_opt ARCH_TYPE=
   ```
   Copy the results to `os/linux_arm_64/decompile` and `os/linux_arm_64/sleigh`. JDK 25 is required.
2. Run `analyzeHeadless … -import ProCaptureLib_64.lib -postScript DecompAll.java out.c`.
3. Extract the ADV7842 init table with `adv7842_regtable.py` and the per-function I2C writes with `i2c_writes.py`.

## 11. Windows (driver 1.3.0.4323, `MWProCapture_Win10_4323.zip`)

Analysed by decompiling `x64/MWProCapture.sys` with the same Ghidra setup (no symbols). It is a C++ AVStream (KS)
driver, but the capture core is the same code as the Linux lib:

- the same HDMI-card input list (pattern at file offset 0x5D418: HDMI, Component, Y/C, CVBS, no VGA)
- the same custom-timing limits (the 166 MHz constant 0x9E4F581) and the same 28.636 MHz free-run arithmetic
- the same status-image logic: `FUN_140017f30` sets show_status only for frame IDs −1…−4, and `FUN_140015f48`
  picks NoSignal/Unsupported/Locking from it

All of §2–§7 therefore apply. The differences are in how settings are reached.

### 11.1 Signing (verified)

- `MWProCapture.sys` has an embedded Authenticode signature: Magewell's EV code-signing certificate (GlobalSign
  EV CA G3, cross-signed to Microsoft Code Verification Root).
- `mwprocapture.cat` is signed by **Microsoft Windows Hardware Compatibility Publisher** (attestation/WHQL).

Changing any byte of the `.sys` invalidates both. 64-bit Windows refuses unsigned or mis-signed kernel drivers,
whether or not Secure Boot is on. A patched driver (route A) loads only:

- in **test-signing mode** (`bcdedit /set testsigning on`, which requires Secure Boot to be off in firmware), with
  the `.sys` and a new catalog signed by your own certificate (`inf2cat`, `signtool`, the cert in Trusted Root and
  Trusted Publishers). The desktop shows a "Test Mode" watermark. Some anti-cheat and DRM software refuses to run
  in this mode.
- or for a single boot via F8 "Disable driver signature enforcement", which is impractical.

You cannot get your own Microsoft attestation signature for a modified Magewell driver: it needs your own EV
certificate and a Partner Center account, and it would be Magewell's binary.

### 11.2 Private settings are registry values (verified strings + loader)

The Linux `'P'` ioctls (HD sync meter, frame-duration threshold, slice level, scan) don't exist as properties on
Windows. They are read from the registry at device start (`CCaptureDevice` init), with these value names:

- `EnableHPSyncMeter`, `FrameDurationChangeThreshold`, `VideoSyncSliceLevel`
- `InputSourceScan`, `InputSourceScanPeriod`, `InputSourceScanKeepDuration`
- `VideoInputSource`, `AutoHAlign`, `SamplingPhase`, `AutoSamplingPhaseAdjust`
- `VideoInputColorFormat`, `VideoInputQuantizationRange`, `LowLatencyStripeHeight`

The key is built at run time as `<driver RegistryPath>\<card name>\Board n, Channel m` (or
`…\Bus n, Device m, Channel k`), i.e. under `HKLM\SYSTEM\CurrentControlSet\Services\<service>\…`. The exact path is
inferred; after installing, search regedit for `VideoInputSource` to find it.

Registry values never touch the signature. A `VideoInputSource` of VGA still goes through the same checked setter,
so it does **not** unlock VGA on the HDMI card.

### 11.3 Hidden diagnostic properties (verified table + handler)

The main Magewell KS property set **`{3A45B930-FF5C-42AA-A5A2-43771B93EBEF}`** has 90 items on the filter. Besides
the public IDs 0–76 it lists hidden IDs `0x20000000` and `0x40000000`–`0x4000000C`:

| ID | Request after KSPROPERTY (24 B) | Data | Function (from handler) |
|---|---|---|---|
| **0x40000005** | `u32 channel; u8 dev8; u8 reg` (30 B) | ≥1 byte, at most 256−reg | **I2C register read (GET) / write (SET)** through the card's I2C master: the same as Linux `GET/SET_I2C_REGISTER` |
| 0x40000006 | `u32 offset` (28 B) | u32 | calls the device object's 32-bit register read/write virtuals: **very likely raw BAR0 register access** |
| 0x40000007 | `u32 cs; u16 reg` (30 B) | u16 | GSPI register (as Linux GSPI) |
| 0x40000001/2/4/8 | offset words | bytes | reads and writes on the card's ID/auth EEPROM object (the one ID 0x40000001 checks for the `MAGEWELL` signature). **Do not write.** |

Call them with `IKsControl::KsProperty` on the DirectShow filter, or `DeviceIoControl(IOCTL_KS_PROPERTY)` on the
device interface, with Flags = `KSPROPERTY_TYPE_GET` (1) or `KSPROPERTY_TYPE_SET` (2).

The public timing properties live in set `{3A45B933-…}`:

| ID | Property |
|---|---|
| 63/64/65 | auto H-align, sampling phase, auto phase |
| 66 | `SetVideoTiming` (28 B) |
| 67 | preferred timings |
| 68 | `SetCustomVideoTiming` (27 B = `MWCAP_VIDEO_CUSTOM_TIMING`) |
| 69/70 | custom timing count / array |
| 71/72 | custom resolutions |

The Windows LibMWCapture SDK wraps these as the same `MWSet…` functions as on Linux.

### 11.4 Consequence for Windows

- **Route B works on stock, signed Windows drivers:**
  1. Select Component (SDK).
  2. Turn input scanning off (registry or SDK).
  3. Set the raw-mode registers through hidden property 0x40000005.
  4. Set a custom timing (SDK).
  5. Capture by explicit slot index (SDK).
- **Route A needs the VGA patch** (`MWProCapture.sys` x64: pattern at 0x5D418, bytes at 0x5D420 `00 20` → `00 02`), **so test-signing mode on Windows.** A Linux machine, or dual-boot, avoids that.
- **Speculative route C (no patch, either OS): untested and risky.** Start the FPGA input writer yourself through
  raw register writes (Windows hidden property 0x40000006; on Linux, `mmap` of `/sys/bus/pci/devices/…/resource0`
  as root), while the lib believes there is no signal. The lib's software frame bookkeeping (frame contexts, sizes)
  is only filled in by its own `video_capture_StartInput`, so this would at least need a first "real" lock (route B
  donor) to populate it. It could also crash the driver. Not recommended before routes A and B are characterised.

## 12. Three channels: sample rate

In CP graphics mode the ADV7842 samples ADC0/1/2 **simultaneously on the same LLC edge**: one "pixel" = one
sample from each channel. Using three channels does not divide the rate; it multiplies the bytes per sample.

| Limit | Value | Source |
|---|---|---|
| ADV7842 ADC / LLC | 170 MHz (graphics, UXGA) | datasheet |
| Driver custom-timing check | < 166 MHz pixel rate | `_IsSupportedCustomVideoTiming` (verified) |
| FPGA processing pipeline | ~166 Mpix/s ("~80 fps at 1920×1080", Magewell spec) | spec sheet; matches the driver limit |
| **PCIe Gen2 ×1 DMA** | ~350–400 MB/s usable | link; the HDMI model is ×1 |

Per-channel sample rate by output format, all three channels running:

| Output format | Bytes per sample-triple | Bits | Max per-channel MSPS (PCIe-bound) |
|---|---|---|---|
| `RGB10` / `BGR10` | 4 | 3 × 10 | **~85–100** |
| `RGB24` / `BGR24` | 3 | 3 × 8 | ~115–130 |
| `Y16` (channel A only) | 2 | 1 × ~10 | ~166 (pipeline-bound) |

For vhs-decode: 3 × 40 MSPS in RGB10 = 160 MB/s, and 3 × 64 MSPS = 256 MB/s, both comfortable.

Other constraints at high rates:

- `cxTotal ≤ 2048` for gapless capture, so the line rate must be ≥ F/2048. At 100 MSPS that is ≥ 49 kHz, i.e.
  `CH1_FR_LL` ≤ 586 crystal clocks. This is within the CP's graphics HS range (UXGA@75 Hz ≈ 94 kHz).
- The analog bandwidth of each jack's input network is unknown (Q11/Q17-type measurement).

## 13. Getting 12 bits through a 10-bit framestore

Premise (inferred): the FPGA keeps 10 bits per lane, most likely `P[35:26]`, `P[23:14]`, `P[11:2]`, i.e. it drops
the two LSBs of each 12-bit channel (or rounds).

**Trick (untested):** make two lanes carry complementary bit ranges of the same signal.

1. Route the same Ain pin to ADC0 and ADC1 (`ADC0_SW_MAN` = `ADC1_SW_MAN`; whether the mux allows one pin on two
   ADCs needs testing). Alternatively split the RF externally onto two jacks.
2. Set `A_GAIN = 0x100` (×1) and `B_GAIN = 0x040` (×0.25, exact in 2.8 format). Channel B is then ≈ A/4, i.e.
   original bits 11…2.
3. Set `PIXBUS_MSB_TO_LSB_REORDER` (IO 0x30[4] = 1, as a read-modify-write: bits 7 and 3 of the same
   register are very likely the clamp enables, doc 12 §4.2). This mirrors the whole 36-bit bus, so the bits the FPGA keeps
   (the top 10 of each 12-bit group) become **bits 0…9 of a channel, bit-reversed**. The lib never writes IO 0x30.
4. In user space, un-reverse each 10-bit lane:
   - from A: bits 0…9 of the sample
   - from B: bits 0…9 of round(sample/4) = bits 2…11 (± rounding)
   - reconstruct: `s = (A_lo10) + 1024·k`, where k is chosen so `s` is closest to `4·B`. This is unique, because
     rounding error (±2) ≪ 1024.
5. The third lane (C) can carry a second signal at 10 bits with `C_GAIN = 0x040` (its bits 2…11), or be ignored.

Cost: two of the three lanes for one 12-bit channel. The colour matrix must be exact identity per lane (RGB→RGB10,
full range), because any cross-channel term destroys the bit fields. Which lane maps to which `P[]` group, and whether
the FPGA truncates or rounds, must be measured: inject a slow ramp and look at the codes.

**Is it worth it?** The ADV7842 datasheet gives 63–64 dB unweighted SNR at 27 MHz, about **10.2 effective bits**.
The two extra bits sit mostly in the noise floor. They help a little with dithering and headroom, but setting the
analog level so the RF fills the ADC range at unity digital gain buys more. Recommended: 10-bit, unity gain,
three channels; keep the bit-reversal trick as an experiment.

## 14. Lock donors: what can satisfy the lib without a driver change

### 14.1 Is there a pure-software way? (verified per input type)

The FPGA input writer only runs while the lib's state is ≥ LOCKING (§4). Per input type on the HDMI card, the lib
needs:

| Input | Lib needs | Fake-able from software? |
|---|---|---|
| Component | CP 0xB1[7] `CH1_STDI_DVALID`: STDI must measure a real sync on HS_IN or a SYNC pin | no (read-only measurement of a pin) |
| CVBS / Y-C | SDP lock (SDP 0x5A/0x56) | no, and the SDP path isn't raw anyway |
| HDMI | TMDS clock detected (IO 0x6A[1,5]), HDMI sync filters locked (IO 0x74[0,1], HDMI 0x07[5]), HDMI timing measurements, and **CP 0xB8/0xB9 `CH1_FCL` ≠ 0** (STDI ch1 sees the HDMI VSync) | no without a source, **but see 14.2** |
| VGA (sync meter) | FPGA sync meter valid | yes with nothing connected, but VGA is not offered on the HDMI card (route A patch) |

None of the status bits can be written. Checked specifically:

- **ADV7842:** every input to the decision (`CH1_STDI_DVALID`, `CH1_FCL`, `CP_LOCK_RAW`, TMDS-clock detect,
  HDMI filter locks, SDP lock) is a read-only measurement. The only related writable controls in UG-214 are
  `BYPASS_STDI1_LOCKING` (CP 0xF5[1]), `CP_FORCE_FREERUN` and the STDI trigger/continuous bits. The bypass only makes
  the line-length/line-count readbacks update without lock. It does not set `DVALID`, which the lib checks first,
  and there must still be a sync to measure.
- **FPGA:** the sync-meter status (BAR0+0x204) is a measurement too, and the lib only consults it in VGA mode.
- **Driver:** the LOCKED/LOCKING state itself is a variable in the driver's memory, not in any device register.
  Changing it would mean modifying the running driver, which is out of scope.

The practical substitute is §16.3: instead of faking the state, re-enable the FPGA writer that the state would have
enabled. The only patch-free, signal-free idea left is the speculative route C
(start the FPGA writer through raw BAR0 writes, §11.4).

**So without a driver change, some external signal is needed.** It does not have to be an analog sync, though,
and it costs a **jack, not an ADC**.

### 14.2 Route D: an HDMI source as the lock donor (recommended, no patch, no analog fiddling)

Three facts make this work (all verified on paper, untested together):

1. The lib runs the ADV7842 with `ADC_HDMI_SIMULT_MODE = 1` in every mode (IO 0x01 bit 7). UG-214 §3.4: in
   simultaneous mode the **TMDS clock detection/measurement, HDMI sync filters and InfoFrame processor stay active
   while the chip processes analog inputs**.
2. For HDMI input the lib sets IO 0x07 = 0x7F, i.e. `SYNC_CH1_HS_SEL = SYNC_CH1_VS_SEL = 11` = HDMI-HS/VS
   *explicitly* (not "auto by PRIM_MODE"). Sync channel 1's STDI, and so `CH1_FCL`, keeps measuring the HDMI syncs
   after PRIM_MODE changes.
3. In HDMI mode the lib never re-writes PRIM_MODE, VID_STD, PLL_DIV or the AFE at run time. Its HDMI status code
   only writes HDMI 0x4C, IO 0x02 (on a status change) and interrupt-clear registers; the interrupt handlers only
   re-run detection.

Recipe:

1. Plug any HDMI source into the card's HDMI input (§14.4). Select **HDMI** in the SDK and wait for LOCKED. The lib
   now takes the capture window (x, cx, y, cy, totals) from the HDMI timing.
2. Through the I2C ioctl / hidden KS property:
   - IO 0x00 = 0x07, IO 0x01 = 0x82: CP to graphics on the ADCs, simultaneous mode kept, IO 0x07 left at 0x7F
   - AFE 0x00 = 0x00 (+ AFE 0x01 as in the VGA setup = 0x06): power the ADCs back up (HDMI mode powered them down)
   - AFE 0x02–0x04: route ADC0/1/2 to the RF jacks (CVBS Ain11, S-video Ain10/12, Component Ain4–6). **All three
     ADCs are free**; the donor uses the HDMI connector.
   - IO 0x02: set colour space so the ADV7842's CP CSC is bypassed (RGB in = RGB out). Re-apply after any lib status
     change, because the lib re-writes IO 0x02 for HDMI.
   - common register set of §7 (`DATA_BLANK_EN=0`, DPP bypass, AA filter, manual clamp, unity gain)
3. Sample clock, two options:
   - **Line-locked to the donor:** set PLL_DIV (IO 0x16/0x17) = the HDMI htotal and leave free-run off. The CP PLL
     then locks to HDMI-HS on sync channel 1, **LLC = the donor's pixel clock**, and the CP's timing equals exactly
     what the lib measured. Pick the HDMI mode by its pixel clock: e.g. VESA 800×600@60 = 40.000 MHz, or a custom
     mode at 40/50/64 MHz via the card's EDID (`MWSetEDID`) and the source's custom-resolution tool.
   - **Crystal-clocked:** `CP_FORCE_FREERUN = 1` with `CH1_FR_LL`/PLL_DIV chosen to reproduce the HDMI line and
     frame timing as closely as the 28.636 MHz grid allows. The donor then only keeps the lib happy.
4. Capture by explicit slot index (§5) in RGB10/Y16 at exactly the HDMI active size.

Gaps: the FPGA window starts at x = hsync + back porch of the HDMI timing and needs htotal ≥ x + cx, so each line
loses htotal − cx samples (and each frame vtotal − cy lines). With a reduced-blanking custom mode (e.g. 2048 active,
2080 total, 3 + 6 lines of vertical blanking) the loss is about 1.5 % + 0.8 %, at fixed, known positions. **This can be removed** by overriding the FPGA window
registers (§16.2).
`cx ≤ 2048`, pixel clock ≤ 166 MHz.

Works identically on Windows with the stock signed driver (I2C via hidden property 0x40000005, §11.3).

Risks (Q20):

- STDI ch1 reporting `CH1_FCL` from HDMI-VS while PRIM_MODE is graphics
- whether the CP PLL locks to HDMI-HS in graphics mode
- whether the FPGA input stage, configured for "HDMI", uses DE or the HS-relative window (with
  `DATA_BLANK_EN=0`, DE from the CP is still generated, so check both)
- the lib reacting to the source's InfoFrames (keep the source at RGB 4:4:4 full range)

### 14.3 Route B donors (analog sync on Component Y)

Any stable composite/component signal works: a cheap composite test-pattern generator, a Raspberry Pi composite
out, a DVD player. **Don't use the VCR's own playback video**: tape sync drops out or jumps (head switch, dropouts,
search), the lib then loses lock, and the FPGA writer stops. The VCR's E-E/tuner output is fine if it is stable.

**Sound card as the sync source: feasible but marginal (Q21).** What STDI needs:

- a periodic HSync with a constant period
- a VSync, recognised from broad pulses in composite sync
- a few hundred mV of negative-going sync into 75 Ω

A sound card can do this if every edge falls on a sample:

| Parameter | 192 kHz output | 96 kHz output |
|---|---|---|
| Samples per line | 12 → line rate **16.000 kHz** (+1.7 % vs NTSC) | 6 → 16.000 kHz |
| HSync pulse | 1 sample = 5.2 µs (spec 4.7 µs) | 1 sample = 10.4 µs (wide) |
| Frame | e.g. 262 progressive lines → 61.07 Hz; 3 VS lines with ~10-sample broad pulses | same idea, coarser |
| Edge jitter | none from the pattern (integer samples), only the sound card's clock jitter | same |

Problems:

- The DAC's anti-imaging filter (~0.45·fs ≈ 86 kHz at 192 kHz) rounds a 5 µs pulse into a ~4 µs-rise blob. The
  sync slicer threshold (`VideoSyncSliceLevel` registry/ioctl, AFE 0x16) may need tuning.
- The output is AC-coupled. Fine: the ADV7842 clamps the sync input.
- Many "192 kHz" outputs roll off well below 86 kHz, and Windows audio may resample. Use exclusive/ASIO mode.

The non-standard 16 kHz / 262-line timing is fine: define a matching custom timing (§7 route B step 3). With
`CP_FORCE_FREERUN`, the sample clock stays on the ADV7842 crystal, and sound-card clock drift only moves the
measured line period by ppm. If it trips the lib's "timing changed" logic, raise `FrameDurationChangeThreshold`.

### 14.4 Channel accounting and donor comparison

The donor occupies a **jack**, not an ADC: Component Y (route B) or the HDMI connector (route D). The three ADCs
remain free for RF on the other jacks (CVBS, S-video Y and C, Component Pb/Pr). The analog audio codec is
independent of video: select line-in with `MWSetAVInputSourceLink(FALSE)` + `MWSetAudioInputSource`, which gives 2
more channels at 48 kHz.

| Donor | Extra hardware | Robustness | Clock |
|---|---|---|---|
| **HDMI (route D)** | any HDMI output: the PC's own GPU on a second output, a Raspberry Pi, a ~$20 HDMI pattern generator | high (digital), lib sees a normal HDMI signal | donor pixel clock (line-locked) or ADV7842 crystal (free-run) |
| Composite generator → Component Y (route B) | ~$15 generator or RPi composite + RCA cable | good | crystal (free-run) or line-locked |
| Sound card → Component Y (route B) | 3.5 mm → RCA cable | marginal (slicer on filtered pulses) | crystal (free-run) |

## 15. Sample continuity: where gaps come from and how to avoid them

### 15.1 Mechanism (verified)

`video_capture_StartInput` programs the FPGA input writer with a window relative to the ADV7842 HS/VS outputs:

- BAR0+0x2024 = `(hend-1)<<16 | hstart`
- BAR0+0x2028 / +0x202C = per-field line ranges `(vend<<16) | vstart`

The window start/width granularity on the Pro Capture HDMI is **1 pixel** (set per product in `_get_device_caps`;
other models use 2 or 4). Samples outside the window are not written. Per line the loss is (CP line total − cx),
and per frame (CP line count − cy).

So **gapless needs x = 0, y = 0, cx = CP htotal, cy = CP vtotal**: the window covers every sample the CP emits,
with `DATA_BLANK_EN = 0` so those samples are real ADC data. Then frame N's last sample is followed by frame N+1's
first sample in the next framestore slot. Reading every slot before it is overwritten (check frame IDs) yields a
continuous stream. Whether the FPGA writer tolerates a window with zero blanking is the remaining hardware question
(Q14).

### 15.2 Per route

| Route | Who sets the window | Gapless possible? | Rate limit for gapless (cxTotal ≤ 2048) |
|---|---|---|---|
| A (VGA + sync meter) | lib, from our **custom timing** (x, y, cx, cxTotal free) | **yes**: x=y=0, cx=cxTotal, cy=lines | any line rate we program, so up to the 166 MHz limit |
| B (analog donor on Component Y) | lib, from our **custom timing** matched to the donor | **yes**, same | F ≤ 2048 × donor line rate: 15.734 kHz → 32.2 MSPS; 31.47 kHz (480p) → 64.4 MSPS; sound card 192 kHz / 6 samples = 32 kHz → 65.5 MSPS |
| D (HDMI donor) | lib, from the **measured HDMI timing**; custom timings don't apply to HDMI | **no, by itself**: x ≥ hsync+hbp, y ≥ vsync+vbp | — |
| D + window override (§16.1) | we re-write BAR0+0x2024/28/2C after the lib | **yes**, if Q14 holds | up to the HDMI mode's limits (≤ 166 MHz, cx ≤ 2048) |

**So an analog composite-sync donor avoids the loss** (route B, choose a line rate high enough for your sample
rate). HDMI needs the small register override in §16.1.

## 16. Direct FPGA register writes (refining route C)

### 16.1 We are not blind: the driver documents the hardware interface

The bitstream itself is hard to read back into logic. 7-series bitstreams can be turned into a primitive-level
netlist with Project X-Ray / `fasm2bels` (the XC7A35T uses the 50T die, which the database covers), but recovering
behaviour from ~20k LUTs is a research project. That isn't needed: the decompiled driver already shows **every
register the FPGA input writer has, the exact values the driver writes, and when**.

Writing *the same registers with the same kind of values* the driver writes, in states the driver itself creates,
is a small, well-defined step. Register map (verified; BAR0 = the lib's register base, which also holds I2C at
+0xC0 and SPI at +0x1C0):

| BAR0 offset | Block | Notes |
|---|---|---|
| 0x0200 | video sync meter | +4 status, +8 frame duration (ref-clock ticks), +0xC line counts |
| 0x0240 | audio capture | |
| 0x0280 / 0x0340 / 0x0380 / 0x03C0 | PCIe ring-DMA / DMA controllers | **never touch: they write host memory** |
| 0x0400 / 0x0440 | PCIe memory writers (host→card) | avoid |
| **0x2000** | **video capture, channel 0** | `+0x20` control: bit0 enable, bit1 interlaced, bits 2–6 field/format flags, [11:8] and [31:16] params; `+0x24` H window; `+0x28/+0x2C` V windows (field 0/1); `+0x5C/+0x64` full/quarter pitch; `+0x60/+0x68` heights; `+0x6C/+0x70` interlaced extra ranges; `+0x74/+0x78` field offsets |
| 0x20B4…0x20F4 | read pipeline 0 | scaler, sizes, colour matrix (§6) |
| 0x2154…0x2194 | read pipeline 1 | |
| 0x2140 / 0x20A0 | pipeline pixel-format/control words | |

Access without a driver change:

- **Windows:** hidden KS property `0x40000006` (verified): request = KSPROPERTY + `u32 offset`, data `u32`. GET =
  `READ_REGISTER_ULONG(BAR0+offset)`, SET = write, through the device object's vtable slots +8/+0x10. **There is no
  bounds check**, so an offset outside BAR0 can crash the machine.
- **Linux:** `mmap` of `/sys/bus/pci/devices/<bdf>/resource0` as root. This is blocked when kernel lockdown is
  active, which Secure Boot usually enables.

Safety rule: only touch the video-capture block (BAR0+0x2000…0x21FF). It writes into the card's own DDR, not host
RAM, so a wrong value there produces garbage frames, not memory corruption. Read every register before writing it,
and restore it afterwards.

### 16.2 Use 1: window override for gapless HDMI-donor capture (low risk)

After the lib has locked on HDMI and called `StartInput`:

1. Read +0x24/+0x28/+0x2C to get the lib's x, cx, y, cy.
2. Write +0x24 = `(cx-1)<<16 | 0` and +0x28 = `(cy-1)<<16 | 0`: same width/height, start at 0.
3. Set the CP line/frame totals (PLL_DIV = cx; free-run line count = cy) so the CP emits exactly cx × cy samples
   per frame.

The software side keeps its own copy of width/height/pitch from `StartInput`, which are unchanged, so the read path
is unaffected. Re-apply after every lib `StartInput` (any signal-status change; watch for the signal-change
notification).

### 16.3 Use 2: "prime and hold" (no donor during capture; medium risk)

Two verified facts make this plausible:

- `video_capture_InterruptHandler` has **no "input started" check**. On each input-frame IRQ it copies the settings
  template that the last `StartInput` stored (0x6C bytes: sizes, format) into the frame context for the slot the
  FPGA reports, and updates the newest-frame index.
- `video_capture_StopInput` only writes 0 to the control register (+0x20) and re-initialises one frame context.
  It leaves the template and the window/pitch registers alone.

Sequence:

1. Lock once with any donor (route B, D, or briefly a PC's HDMI output) using exactly the final geometry.
2. Read and save the control word at +0x20 while capture runs.
3. Remove the donor. The lib goes to NO SIGNAL and calls `StopInput` once (control = 0). On loss of signal it writes
   nothing to the ADV7842 in HDMI or component mode (§14.2), so our CP settings survive.
4. Write the saved control word back to +0x20 (plus the window override if wanted). The FPGA writer runs again; IRQs
   fill frame contexts from the stale but correct template.
5. Capture by explicit slot index (§5). The lib's state stays NO SIGNAL, which is irrelevant for explicit-slot reads.

Unknowns (Q22):

- whether input-frame interrupts stay enabled after the stop (`video_capture_SetIntEnables` is not called on the
  stop path, so probably yes)
- whether `MWStartVideoCapture` / the SDK capture thread accepts explicit-slot requests while the state is NO SIGNAL
- whether any other lib path periodically re-zeroes +0x20. None was found: only `StopInput` and the
  capture-settings handler write it.

If it works, the donor is only needed for a few seconds at start-up. It could be any HDMI-out device or a short
sound-card burst on Component Y.

### 16.4 How often does the control word need rewriting, and can the donor go away completely?

- **After priming:** the lib only writes BAR0+0x2020 (via `StopInput` or the capture-settings handler) on its own
  signal-status events. With no signal present and input scanning off, there are none. In practice: write the word
  once after the donor is removed, then run a cheap watchdog (read +0x20 every ~100 ms, rewrite if it reads 0).
- **The prime is per driver load.** The template that the IRQ handler copies into frame contexts lives in the
  driver's memory. It is lost on reboot, driver reload, suspend/resume or device reset, and replaced whenever the
  lib sees a new signal.
- **Never-primed default (verified):** `_InitFrameContext` initialises the template to **720×480, 4:3, full pitch
  0xB40 = 2880 bytes (720×4), quarter 360×240 / pitch 0x5A0**, and `StopInput` resets slots to the same defaults. A
  freshly loaded driver therefore already has a usable 720×480 template.
- **Record-once / replay variant (untested, Q23):**
  1. Once, with any donor whose window is 720×480 progressive (e.g. 480p component, or 720×480 HDMI), dump the
     capture-block registers BAR0+0x2020…0x2078. These include the device-constant fields (pitch high bits from a
     per-card constant, control-word format fields) that we cannot derive from the code alone.
  2. Afterwards, on every boot, **with no donor at all**: configure the ADV7842 over I2C, write the recorded
     registers (window overridden to start at 0), and capture by explicit slot.
  3. The geometry is then fixed at 720×480 (the default template, hard-coded in `_InitFrameContext`). For larger
     frames without a runtime donor, use route A (§17.3) or a one-time prime (§16.3, §17.2).

### 16.5 Sample rates once the lib's lock logic is out of the loop

The sample rate is purely the ADV7842's LLC (PLL_DIV × CP line rate, both set over I2C). The donor and the template
only fix the frame **geometry**. The lib's 166 MHz custom-timing check no longer applies. Remaining limits:

| Limit | Value | Kind |
|---|---|---|
| ADV7842 ADC / LLC | 170 MHz | datasheet maximum, hard |
| CP PLL HS input range | up to ~100+ kHz (graphics up to UXGA@85 ≈ 106 kHz) | inferred from supported modes |
| FPGA input/processing | ~166 Mpix/s (≈ Magewell's "80 fps 1080p") | spec, probably holds to 170 |
| PCIe Gen2 ×1 | ~350–400 MB/s | hard |

| Output format (channels × bits) | Bytes/sample point | Max rate per channel |
|---|---|---|
| RGB10 (3 × 10) | 4 | ~85–100 MSPS (PCIe) |
| RGB24 (3 × 8) | 3 | ~115–130 MSPS (PCIe) |
| Y16 (1 × ~10) | 2 | ~170 MSPS, at ~340 MB/s (PCIe-tight) |
| GREY / Y8 (1 × 8) | 1 | 170 MSPS (ADC limit) |

For gapless capture, the CP line must equal the template width (§15). The line rate = F / width must stay within the
CP PLL range:

- with a 2048-wide template: 170 MHz → 83 kHz lines (fine)
- with the 720-wide default template: about 75–80 MSPS before the line rate exceeds ~110 kHz

So high rates want a wide template, which means one prime with a wide donor per driver load.

## 17. Can the frame geometry be set in advance? Donor-free at full rate

This settles the question "can we reconfigure the default 720×480 template ourselves (SDK or otherwise), to get a
bigger donor-free frame at the maximum sample rate?"

### 17.1 There is no SDK / settings path to the framestore geometry (verified)

The geometry the reader uses is the per-slot **frame context** (width = field [2], height = [3], full pitch =
[0x15]). Two facts close every software door to enlarging it:

- **Only `StartInput` writes the template**, and `StartInput` is called from exactly one place,
  `house_keeping_thread_proc`, on a signal-status change that turns capture on (§4). No ioctl, SDK call, registry
  value or KS property calls it. `MWCaptureVideoFrame…`'s `cx`/`cy` are the **destination** size; the Eco-capture
  path does not exist in the PCIe lib (USB only).
- **The reader clamps the source to the context size.** In `_vpp_begin_get_frame`, the requested source rectangle
  (`param_9`) is clamped to `local_fc`/`local_f8`, which are the context width/height from
  `video_capture_GetFrameContext`. So even if the FPGA were made to write a 2048-wide frame, a 720×480 context makes
  the reader copy only 720×480 of it.

So: **you cannot pre-configure a larger frame through the SDK or any setting.** The 720×480 default is hard-coded
in `_InitFrameContext` (`[2]=0x2D0`, `[3]=0x1E0`, pitch `[0x15]=0xB40`); the only ways to change the working
geometry are to let detection set it, or to patch those constants.

### 17.2 One prime holds for the whole driver session (verified — strengthens §16.3)

`StopInput` (signal loss) re-initialises **only the current slot** (`param_1 + 0xA4 + slot*0x6C`); it does **not**
touch the master template at `video_capture + 0x38`. The IRQ handler copies that master template into each slot it
fills. Therefore, once `StartInput` has run at a chosen geometry, that geometry survives signal loss and is reused
every time the FPGA writer is re-enabled — until the driver is reloaded or the lib detects a *new* signal.

Consequence for prime-and-hold (§16.3): the donor is needed **once per driver load**, at the target geometry, not
during capture. After priming, remove it and re-enable the writer (§16.2/§16.3) with the control word; the large
template is still in place.

### 17.3 The genuinely donor-free, full-geometry, full-rate path is route A

Route A (§7) needs **no donor ever**: the ADV7842's CP is forced to free-run and generates its own HS/VS from the
28.636 MHz crystal; the FPGA sync meter measures that self-generated sync, so detection "succeeds" with nothing
connected. Because detection succeeds, `StartInput` runs **with our custom timing**, which sets the template to any
width/height we choose — through the normal path, correctly. This is the only way to get an arbitrary geometry with
no external signal at any point.

Its single cost is that the lib must accept **VGA** as the input source, which the HDMI card's input list omits
(§2). That is the 4-byte data patch of route A (Linux; Windows needs test-signing; the AIO card needs no patch).
Without that patch there is no way into the sync-meter branch: the branch is gated on input source == VGA, the
input source is range-checked and stored in driver RAM, and RAM is not reachable through the I2C/BAR0 routes.

### 17.4 Options side by side

| Approach | Lib patch? | External signal? | Geometry | Max gapless rate | Where |
|---|---|---|---|---|---|
| **Route A — VGA free-run + sync meter + custom timing** | yes (VGA input-list; AIO: none) | **never** | **any** (custom timing) | ADC/PCIe limited | §7, §17.3 |
| Prime-and-hold | no | **once per driver load** (any size) | donor's size, then held | ADC/PCIe limited | §16.3, §17.2 |
| Record-once / replay | no | never | **fixed 720×480** | ~75–80 MSPS (720 wide) | §16.4 |
| Patch `_InitFrameContext` defaults | yes (constants) | never | the patched size | ADC/PCIe limited | §17.5 |

Max rate is the same for every full-geometry option, because once the lock logic is satisfied the rate is just the
ADV7842 LLC and PCIe bandwidth (§16.5): roughly **85–100 MSPS/channel in RGB10 (3 ch), ~115–130 in RGB24, ~170 MSPS
single-channel in Y8/Y16**. For gapless capture at a high rate, the template must be wide (line rate = rate /
width must stay in the CP PLL range), so route A should use a wide custom timing (e.g. 2048 active).

### 17.5 If a patch is acceptable, route A beats patching the default template

Patching the `_InitFrameContext` constants (720×480 → e.g. 2048×1024, pitch ×4) would give a larger **no-donor**
default for the replay path. But it is more fragile than route A: the FPGA window/pitch registers and the VFS slot
size must be made to match by hand, and the constants recur (full and quarter contexts, `StopInput` reset). Route A
reuses the lib's own timing math and needs only the one-line input-list change, so for the HDMI card it is the
better patch. Patching the default template is noted only as an alternative.

### 17.6 Caveat: framestore slot size

Any large geometry also needs the on-board DDR framestore partition (VFS full-frame slot, size reported by the FPGA
at BAR0+0x28 / `xi_device_get_vfs_full_frame_size`) to hold `width × height × 4` bytes per slot across all slots.
vhs-decode-sized frames (e.g. 2048×1024×4 = 8 MB) are fine; verify the reported slot size before going larger
(Q24).

## 18. Spoofing a different card model (AIO) to unlock VGA — assessed, not viable

Idea: the AIO front-end lists VGA; make the stock driver load it instead of the HDMI front-end, so VGA becomes
selectable without patching the driver. Attractive because it would be a *card-side* change, leaving the signed
Windows `.sys` untouched.

**The PCI device ID is the wrong lever (verified).** The front-end is chosen in `_get_device_caps` by a **product
ID the FPGA reports in a BAR0 register** (`xi_device_get_product_id` → `pci_read_reg32(BAR0+8)`), switched 0x102→AIO,
0x103→DVI, **0x104→HDMI** (our card), etc. The PCI device ID (0x1CD7:0x0004) is used only by the GPL shim's
`pci_device_id` table to decide which devices the driver *binds*. So changing the PCI device ID does not change the
front-end: the lib still reads 0x104 from BAR0 and picks the HDMI front-end. (The PCI device ID is itself emitted by
the bitstream's PCIe core, not settable from the host at runtime, so there is no non-persistent host-side change
here at all.)

**Changing the real key means changing the card, persistently.** To make the driver pick another front-end you must
change what BAR0+8 returns, i.e. modify the bitstream/flash. That is persistent (reversible by writing the original
back; the golden image gives brick recovery, doc 04), needs the flash-write path (doc 05), and is not a runtime
trick. Whether a *targeted* 1-word flash edit suffices or it requires rebuilding the bitstream (product ID as an
INIT constant, with CRC) is unverified.

**Even if done, AIO is the wrong front-end for this board (verified).**

- No product ID maps to the one front-end that would be ideal — the **bare `adv7842`** (type 6), which natively
  lists VGA and creates no second chip. No product ID resolves to it as a *top-level* front-end in this firmware,
  so it cannot be reached by spoofing — but it is not dead code: it is the shared inner ADV7842 driver that the
  HDMI, DVI, AIO and Dual-DVI wrappers each instantiate (see below).
- The only reachable VGA-capable ADV7842 product is **AIO (0x102)**. `xi_front_end_aio_create` builds the adv7842
  front-end (fine) **and a second receiver**: for the AIO board that is either the **GV7601 SDI chip** (selected
  here via the `0x1067d9` flag) or an FPGA SDI core. The HDMI card has neither. `gv7601_create` bit-bangs an
  AIO-specific GPIO reset/mux sequence and talks to the chip over GSPI; on the HDMI board those GPIO lines mean
  something else (they may reset the ADV7842, the audio codec or the EDID buffer), and the SDI/GSPI FPGA blocks are
  absent. At best the device comes up in a mismatched state with AIO housekeeping polling a dead SDI input; at worst
  the stray GPIO writes disturb the parts we need.

**Verdict.** PCI-ID spoofing achieves nothing (wrong key). Product-ID spoofing is a persistent, risky flash change
that loads a front-end built for hardware this card lacks. Its only appeal — keeping the Windows driver stock and
signed — is outweighed by the flashing risk and the front-end mismatch, and it is strictly worse than route A's
reversible input-list patch (trivial on Linux, no signing issue) or prime-and-hold (no modification, donor once per
boot). Not recommended.

## 19. Route E: fake the lock by aliasing an I2C map (no donor, no patch) — verified on hardware

**Status (2026-11-19):** works as described, on driver 1.3.0.4076 under Windows, from a non-elevated process. EDID RAM at
0x44 reads back the fake bytes; the driver goes to LOCKING within 0.1 s and the FPGA writer runs. Differences from the
plan below: the lib first matches its own table timing (for 480 lines: 636×477 at y = 3) and rewrites PLL_DIV from that
cxTotal. A gapless window needs a custom timing stored with `MWSetCustomVideoTimings`, followed by a brief blanking of
the fake bytes so the lib re-detects (`mwadc map-alias lock --full-frame`). CH1_FCL has 13 bits, so frames longer than
73 ms need a faster fake frame rate (`--fake-hz`); the FPGA follows the real syncs regardless. Free I2C addresses
cannot be probed (no NACKs); 0x46 worked. Details: doc 09 hardware log, doc 12 Phase 4b.

Prompted by the question "can we make the driver see a lock without a donor?". Sources: UG-214 §10.7 (sync routing) and
§15.1 (I2C maps), re-decompiled `ProCaptureLib_64.lib` (Ghidra 12.2 in the OrbStack VM, `~/proj/out.c`).

### 19.1 Negative result: no internal sync source in the ADV7842

UG-214 Figure 119 / `SYNC_CH1_HS_SEL`, `SYNC_CH1_VS_SEL` (IO 0x07): sync channel 1 (the one the lib's STDI check uses)
can only take HS_IN1, HS_IN2, HDMI-HS, and the sync-slicer outputs (`EMB_SYNC_1`, from the SYNC pins). The CP's free-run
generator is **not** a selectable STDI input. STDI cannot measure the chip's own free-run sync.

### 19.2 What the Component lock check really reads (verified, `_GetCPSignalStatus` @ 00109e90)

With Component (or VGA without sync meter) selected, the whole signal decision comes from **seven reads at I2C address
0x44 (the CP map)**; read errors are ignored (the byte stays 0, which means "no signal"):

| CP reg | Used as |
|---|---|
| 0xB1 | bit7 `CH1_STDI_DVALID` (must be 1, else no signal); bit6 interlaced |
| 0xB5 | bit7 must be 1; bits 4:3 / 6:5 = HS/VS polarity; bits 1:0 = sync type (1 → HS/VS, 2, else 4) |
| 0xB8, 0xB9 | `CH1_FCL`: frame duration = `((B8&0x1F)<<8 \| B9) × 2.56e9 / 28.636e6` in 100 ns units |
| 0xB3, 0xB4 | `B3>>3` = VS line count, `((B3&7)<<8 \| B4) + 1` = frame line count |
| 0xC8 | read, and rewritten if it differs from a computed value (harmless) |

Then IO 0x42[2] (`CP_LOCK_RAW`) picks LOCKED vs LOCKING; both start the FPGA writer. Nothing else in the ADV7842
front-end reads the CP map for Component. (HDMI reads IO 0x6A/0x74/0x83 and HDMI-map registers, so it can't be faked
this way: the IO map is not relocatable. CVBS/Y-C reads SDP map 0x90 regs 0x5A/0x56/0x52/0x59 and then uses a **hard-coded**
720×480 or 720×576 timing, so it could be faked the same way, but it leaves the CP path unselected.)

### 19.3 The trick

UG-214 Table 96: 11 of the 12 maps have a programmable I2C address (IO map registers 0xF1…0xFE, e.g. CP = IO 0xFD,
EDID = IO 0xFA). The IO map stays at 0x40 and is always reachable. The **EDID map is 256 bytes of plain read/write RAM**
(UG-214 §8: "read/write mode through the general I2C interface at the EDID Map I2C address").

1. Select Component through the SDK. The lib runs `_SetInputType` against the real CP/AFE.
2. Configure the raw mode on the real CP (common register set of §7, free-run, `CH1_FR_LL`, line count 525).
3. Move the CP map: IO 0xFD = a free 8-bit address (e.g. 0x46). Then move the EDID map onto the CP's old address:
   IO 0xFA = 0x44. (Order matters: never two maps on one address.)
4. Write the fake readbacks into EDID RAM through 0x44, for example 525 lines, 59.94 Hz, progressive, HS/VS
   (`mwadc map-alias`, doc 12 Phase 4b, computes these from the frame rate of the free-run plan):

   | reg | value | meaning |
   |---|---|---|
   | 0xB1 | 0x80 | DVALID, progressive |
   | 0xB5 | 0xF9 | valid, both polarities set, sync type 1 |
   | 0xB8, 0xB9 | 0x07, 0x4A | FCL = 1866 → 16.68 ms (59.94 Hz) |
   | 0xB3 | 0x1A | VS lines = 3, frame lines high bits = 2 |
   | 0xB4 | 0x0C | frame lines = 0x20C + 1 = 525 |

   The lib now reports a valid, stable 525-line 59.94 Hz Component signal. A 720×480p60 table entry matches by itself;
   `MWSetCustomVideoTiming` with the reported `syncInfo` gives any other geometry (§7 route A step 4).
5. The lib then runs `StartInput` as for route A and re-writes PLL_DIV (IO map, still real) from the custom timing's
   `cxTotal`. Its writes to "CP" (0x8F/0x90 free-run line length, 0xAB/0xAC, 0x91, 0xC3, 0xC8) land in EDID RAM, away
   from the fake bytes, and are **lost**, so we own the real CP's `CH1_FR_LL` / line count at the new address.
6. Restoring is optional: IO 0xFD = 0x44, IO 0xFA = 0x6C puts the maps back (IO map is always reachable). For continuous
   capture, leave the alias in place; the lib sees a permanent "signal".

Everything uses only the I2C access (Linux ioctl `0xC0125016/0x40125017`, Windows hidden property 0x40000005), which
takes the 8-bit device address explicitly, so it works on the stock signed Windows driver. It gives route A's result
(any geometry, no donor) without the VGA patch, and also removes the "one prime per driver load" restriction of §16.3.

### 19.4 Risks (all untested)

- The EDID map may not behave as plain RAM at offsets 0xB1…0xB9 (UG-214 mentions a 512-byte EDID RAM with checksums at
  0x7F/0xFF/0x17F/0x1FF; check which 256-byte page the map exposes, and that EDID_A/B_ENABLE state doesn't matter).
- Another device on the card's I2C bus might already use the chosen address; probe for NACK first.
- The lib's CP-map reads/writes are no longer visible to the chip, so anything else the lib sets up through CP writes
  after the alias (for example `_SetInputType` on an input change) must be redone by us. Keep input scan off.
- `IsSyncInfoChanged` resets lib state when the fake values change; keep them constant.
- Writing the wrong IO 0xF1…0xFE register can make the chip unreachable until a reset (IO 0xFF[7] `MAIN_RESET`
  restores default addresses). A power cycle also resets them.

## 20. Authentication (decompile of `_init_devices`, `ds28e01_*`, `xilinx_dna_*`)

- The driver does **not** check the bitstream, and does **not** act on the authentication result either. `_init_devices`
  reads the DS28E01 for the `MAGEWELL` tag at memory 0x18, runs the SHA-1 challenge, and feeds the stored secret to the
  DNA block. The results (`ds28e01_is_auth_passed` = BAR0 block +0x2C, `xilinx_dna_is_auth_passed` = block +0x180 bit 1)
  are read only inside these functions; no caller branches on them.
- The SHA-1 engine and the comparison are **FPGA logic** (the host only writes the challenge words and the secret).
  Enforcement, if any, therefore lives in the Magewell bitstream (what it does on failure is unknown: possibly degraded
  or watermarked output). A custom bitstream is not checked by anything and needs none of it; a patched copy of the stock
  bitstream keeps it working because the DS28E01 and the device DNA belong to this card.
- Writing flash needs no authentication (doc 05 §3).
