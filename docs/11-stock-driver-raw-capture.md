# 11 — Raw ADC capture through the stock Magewell driver and firmware

How raw ADV7842 samples are captured with Magewell's own signed driver and bitstream, no patch and no external signal.
`mwadc capture` (doc 12) implements exactly this sequence; the analog side (clamp, usable swing) is doc 13.

Sources: Ghidra decompilation of `ProCaptureLib_64.lib` (Linux driver 1.3.4458) and `MWProCapture.sys` (Windows
1.3.0.4323), SDK 3.3.1 headers, ADI UG-214/UG-206. Verified on two Pro Capture HDMI cards (product 0x104 rev A, firmware
0x10022) with Windows driver 1.3.0.4076, 2026-11-19/20.

## 1. Summary

| | |
|---|---|
| Channels | 3 (ADC0/1/2, sampled on the same clock edge) in RG10, or ADC0 alone in Y16 |
| Resolution | 10 bits on ADC0; ADC1/ADC2 effectively 9 bits (§5) |
| Sample rate | 12.8–166 MSPS; 3 channels up to ~100 MSPS (PCIe), 1 channel up to 160 MSPS (driver limit 166) |
| Continuity | gapless: every sample of every line and frame |
| Frame size | up to 2048 × 2048 samples (16.8 MB in RG10); 8 framestore slots in the card's 256 MB |
| Needs | nothing connected but the signal; works from a normal (non-admin) process |

The data path: ADV7842 component processor (CP) in forced free-run → 36-bit bus → FPGA framestore (4 bytes per
sample point) → DMA through the colour matrix (identity when input and output colour formats match) → host.

## 2. What the driver does on its own (verified in the decompile)

**Inputs.** The front-end is chosen by the product ID the FPGA reports (BAR0+8 = 0x104 → HDMI front-end). It offers
HDMI, Component, Y/C and CVBS, not VGA. Component routes Y/Pr/Pb (Ain4/5/6) to ADC0/1/2, CVBS (Ain11) to ADC0,
S-video Y/C (Ain10/Ain12) to ADC0/ADC2. Which ADC can reach which pin: doc 13 §2.

**ADV7842 setup.** All maps at the ADI default addresses (IO 0x40, CP 0x44, AFE 0x4C, SDP 0x90, EDID 0x6C, HDMI
0x68, …). `OP_FORMAT_SEL` = 0x42: 36-bit 4:4:4 SDR, all 12 bits per channel reach the FPGA. On a sync change the lib
rewrites PLL_DIV (IO 0x16/0x17, = cxTotal of the matched timing), CP 0x8F/0x90, 0xAB/0xAC, 0x91, 0xC3, 0xC8. It never
writes CP 0xBF (free-run), CP 0xBD (DPP bypass), AFE 0x05 (AA filters), the manual clamp values, the CP offsets or IO
0x30, so those stay as we set them.

**Signal detection (Component).** Every 50–100 ms `_GetCPSignalStatus` reads six CP-map registers at 0x44 (read errors
count as "no signal"):

| CP reg | Used as |
|---|---|
| 0xB1 | bit 7 `CH1_STDI_DVALID` (must be 1); bit 6 interlaced |
| 0xB5 | bit 7 must be 1; HS/VS polarity; sync type |
| 0xB8, 0xB9 | `CH1_FCL`: frame duration = 13-bit value × 256 crystal clocks |
| 0xB3, 0xB4 | VS line count; frame line count − 1 (11 bits) |

The measured timing must then match a built-in table timing or a stored **custom timing** (same sync type and interlace,
line counts ±1, frame duration within a threshold, cxTotal < 4096, x + cx ≤ cxTotal, cxTotal × lines / duration
< 166 MHz). Result: UNSUPPORTED (no match), else LOCKING or LOCKED (IO 0x42[2]). **LOCKING is enough**: the
housekeeping thread then runs `StartInput`, which programs the FPGA input writer with the timing's window and sets
PLL_DIV = cxTotal.

STDI only measures sync arriving on a sync pin; the CP's own free-run generator cannot be routed to it. With nothing
connected the driver therefore never sees a signal — hence the trick in §3.

**Reading frames.** If the capture call gets an explicit framestore slot index (0 … slots−1) instead of the
"newest/next" constants, the lib never substitutes its "No signal / Locking" placeholder images and copies the slot as
the FPGA wrote it. `mwadc` reads every slot in order and checks the device timestamps for skipped or torn frames.

**Window and continuity.** The FPGA writer stores [x, x+cx) × [y, y+cy) of the CP's output, at 1-pixel granularity on
this card. Gapless capture needs x = y = 0, cx = cxTotal = CP line length, cy = CP lines, and `DATA_BLANK_EN = 0`
so blanking carries real samples. The frame geometry comes only from `StartInput` (i.e. from detection); a
never-primed driver holds a 720 × 480 default, which the custom timing replaces (smaller geometries like that work
too, they only cost more wake-ups per second).

## 3. The capture sequence (route "alias", verified)

11 of the 12 ADV7842 maps have a programmable I2C address (IO 0xF1–0xFE); the IO map stays at 0x40. The EDID map is
256 bytes of plain RAM. Moving the real CP away and putting the EDID RAM at 0x44 lets us write the six bytes the lib
reads.

1. Select Component through the SDK (input scan off; SDK input colour = output colour, full range). The lib sets the
   ADV7842 up for Component.
2. Apply the raw recipe to the real CP while it is still at 0x44 (doc 12 §3): ADC routing, graphics mode, free-run
   (`CP_FORCE_FREERUN`, `CH1_FR_LL`, line count), PLL_DIV = line width, `DATA_BLANK_EN = 0`, DPP bypass, AA filters
   off, manual gain 1.0, CP offsets, analog clamp on/off, and `INTERLACED` (CP 0x91[6]) = 0. With a real signal on
   a Component jack (e.g. composite on Y, sync on green) the lib detects it in step 1 (PAL: 864 × 625, 25 Hz) and
   sets `INTERLACED`; the free-running CP then produces fields and the FPGA input writer never completes a
   progressive frame: no frames at all, the card looks armed and locked (found 2026-11-20 with a DVD player on Y).
3. IO 0xFD = 0x46 (CP map moves), then IO 0xFA = 0x44 (EDID map onto the CP's old address). Order matters: two maps
   must never share an address. This I2C path reports no NACKs, so a free address cannot be probed; 0x46 is no ADV7842
   default and worked.
4. Write a fake stable progressive HS/VS signal into the EDID RAM at 0x44 (B1, B3, B4, B5, B8, B9), with the real line
   count and the real frame rate. CH1_FCL has 13 bits, so frames longer than 73 ms (≤ 13.7 Hz) are reported as 14 Hz;
   the lib uses the duration only for timing matching, while the FPGA follows the real CP syncs.
5. The driver sees the signal within ~0.1 s, but first matches a built-in table timing (e.g. 636 × 477 at y = 3 for
   480 lines), which would lose samples. So: store a custom timing x = y = 0, cx = cxTotal = width, cy = lines with
   `MWSetCustomVideoTimings` (the single-timing call stores nothing and fails without a signal), blank the fake signal
   (B1 = 0) until the driver drops it, and rewrite it. The driver re-detects and locks with the full window.
6. Check the reported window (width × lines at (0,0)), capture by slot index.
7. Afterwards: maps back (EDID first), our custom timing removed, analog clamp on, the original input re-selected (the
   lib re-initialises the ADV7842).

The lib's own CP writes after step 3 land in EDID RAM, away from the fake bytes, so the real CP keeps our clock.

**Not possible this way:** HDMI (its detection reads the IO map, which cannot move) and CVBS/Y-C (detection reads the
SDP map and then uses a fixed 720 × 480/576 timing; the CP path is not selected).

## 4. Clock, frame size, rates (measured)

Free-run: line rate = 28.63636 MHz / `CH1_FR_LL`, sample rate = PLL_DIV × line rate, PLL_DIV = line width (gapless).
`mwadc` picks the widest line ≤ 2048 that gives the requested rate exactly (within the crystal grid), e.g.:

| Rate | Window | Frame rate | Notes |
|---|---|---|---|
| 40.000 MSPS | 2024 × 2048 (CH1_FR_LL 1449) | 9.65 Hz | 2024 = 23 × 88: exact on the 88/63 grid |
| 160.000 MSPS | 1760 × 2048 (315) | 44.4 Hz | Y16 |

Throughput on PCIe Gen2 ×1, 2048 × 2048 frames, all gapless (tone phase across frame boundaries 0 ± 2 samples, in-line
spacing ratio 1.00):

| Format | Rate | MB/s | Result |
|---|---|---|---|
| RG10 (3 ch) | 40 / 60 / 80 / 100 MSPS | 160 / 239 / 316 / 389 | no frames skipped |
| RG10 (3 ch) | 120 MSPS | ~409 | frames skipped and torn: PCIe limit |
| Y16 (ADC0) | 100 / 140 / 160 MSPS | 198 / 279 / 319 | no frames skipped |

Line rates of 19.5–91 kHz were used; the CP's HS range is assumed to be 10–110 kHz. 2048 lines is the most the fake
STDI can report (11 bits), 2048 samples per line the most the lib accepts for a gapless window (cx = cxTotal ≤ 2048).
A 2048 × 2048 RG10 frame is 16.8 MB; 8 slots fit easily in the 256 MB on-board memory.

## 5. Sample format (measured)

- **RG10:** one little-endian 32-bit word per sample instant, 2:10:10:10, bits 31:30 always 1, packed R:G:B =
  ADC2:ADC0:ADC1: ADC0 in bits 10–19, ADC1 in 0–9, ADC2 in 20–29 (mux sweep). ADC0 uses every code. ADC1/ADC2 arrive with 2× scale and their lowest bit always 0
  (with CP gain 0x100 or 0x080 alike), so they carry 9 bits; where the bit is lost is open (doc 09).
- **Y16:** ADC0 only, 10 bits MSB-aligned in 16 (low 6 bits 0).
- **CP offsets** (CP 0x77–0x7A) only take effect when all four bytes are written in one transfer. In graphics mode
  with CSC pass-through the output otherwise sits at black = code 0 and AC signals lose their negative half. A = 0x200,
  B = C = 0x300 put all channels near mid-scale (A adds as is; B/C are centred on 0x200 and move in 2-code steps).
- The stock firmware keeps 10 of the ADV7842's 12 bits. A 12-bit trick for one channel (same input on two ADCs at
  gains ×1 and ×0.25, recombined in software) is possible in principle but untested; with ~10.2 effective bits at
  27 MHz the gain is small. All 12 bits would need a custom FPGA bitstream.

Noise floor (open input): 1.4 codes rms; no single-sample outliers in 800 k samples at 40 MSPS.

## 6. Linux

The Linux driver is the same core (the decompiled lib). The I2C path is the private ioctl pair
`GET/SET_I2C_REGISTER` (`0xC0125016` / `0x40125017`, doc 07), the SDK calls are the same, so the sequence of §3 applies
unchanged. `mwadc` is Windows-only so far.

## 7. Reproducing the analysis

Tools in `tools/re/` (see `tools/README.md`): Ghidra 12.2 headless (`DecompAll.java`), then `adv7842_regtable.py` for
the ADV7842 init table, `i2c_writes.py` for per-function I2C writes and `ks_property_sets.py` for the Windows KS
property tables.
