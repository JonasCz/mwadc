# magewell-raw-capture

Raw multi-channel ADC capture with a **Magewell Pro Capture HDMI** (PCIe; Artix-7 + Analog Devices ADV7842) on its
**stock driver and firmware**, for [vhs-decode](https://github.com/oyvindln/vhs-decode) (FM RF from VCR head
amplifiers, hi-fi audio RF, composite).

- 3 synchronous channels × 10 bits, gapless, exactly 40 MSPS (up to ~100 MSPS for three channels, 160 MSPS for one),
  frames up to 2048 × 2048 samples, plus the card's line-in audio, resampled onto the RF sample clock (exactly 48000 samples per 40 M RF samples, doc 12 §9).
- No external sync signal, no driver patch, nothing flashed; works with the signed Windows driver from a normal user
  account. The trick: the ADV7842 free-runs as a raw digitizer, and the driver's lock check is satisfied by moving the
  chip's CP register map and putting fake sync readbacks in its EDID RAM (doc 11).
- Usable RF swing on an unmodified card: ≈ 780 of 1024 steps on one channel, or ≈ 444 on every channel (doc 13).

```
mwadc\scripts\build.cmd
dist\mwadc.exe list
dist\mwadc.exe -b 0 capture --seconds 10             # 3 channels at 40 MSPS, clamp off
dist\mwadc.exe export sessions\<time>_capture         # adc0.s16, adc1.s16, adc2.s16 for vhs-decode
```

## Documentation (`docs/`)

| # | File | Contents |
|---|---|---|
| 01 | `01-goal-and-requirements.md` | What vhs-decode needs, what the card delivers |
| 02 | `02-hardware-overview.md` | Card family, components, measured basics |
| 03 | `03-adv7842-raw-adc-path.md` | The ADV7842 CP as a free-running raw digitizer |
| 06 | `06-driver-and-register-map.md` | Driver structure, FPGA BAR0 blocks, DMA |
| 07 | `07-userspace-adv7842-access.md` | Hidden KS properties (Windows) and private ioctls (Linux) for I2C/BAR0 access |
| 09 | `09-open-questions.md` | What is still unknown and how to find out |
| 10 | `10-references.md` | Source material and external links |
| 11 | `11-stock-driver-raw-capture.md` | How the stock driver works and the capture sequence; rates, frame sizes, sample format |
| 12 | `12-mwadc.md` | The `mwadc` tool: build, commands, what it writes, output files, helpers |
| 13 | `13-analog-inputs.md` | Analog clamp, usable swing, one vs. two RF channels, board options, bandwidth |
| 14 | `14-front-end-gain.md` | Measured data path: CP gain (12-bit), analog range (AFE 0x0C), offsets, anti-alias filters, calibration math |

`mwadc/` is the capture tool (Rust workspace, Windows): `core` library, `mwadc.exe` CLI and `mwadc_ffi.dll` C API, which MISRC-GUI uses as a capture source (doc 12 §7). GPL-3.0-or-later (`LICENSE`). `tools/` has the WAV/label exporter, the interactive capture viewer and
the reverse-engineering scripts.

## Conventions

- Register notation follows ADI UG-214: `NAME, Addr <map> (<block>), Address 0xRR[bits]`, with 8-bit I2C addresses
  (IO 0x40, CP 0x44, AFE 0x4C, …).
- "Verified" means read from a datasheet, driver source or decompiled binary; "measured" means observed on the card.
