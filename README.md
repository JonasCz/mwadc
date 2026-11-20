# magewell-raw-capture

Repurposing a **Magewell Pro Capture HDMI** (PCIe, Xilinx Artix-7 XC7A35T + Analog Devices ADV7842)
as a raw multi-channel ADC streamer for [vhs-decode](https://github.com/oyvindln/vhs-decode)
(FM RF capture from VCR head amplifiers), without any hardware modification.

## Why this card

- Analog inputs already on the bracket (VGA/component, S-video, composite, analog audio) despite the "HDMI" name.
- ADV7842 contains four 12-bit, 170 MHz ADCs with a documented "graphics digitizer" path that is essentially a raw ADC.
- FPGA bitstream is **unencrypted**, stored in QSPI flash with a Xilinx golden/update (MultiBoot) layout, and the
  vendor SDK exposes **unauthenticated read/erase/write of the whole flash** over PCIe.
- A diagnostic ioctl in the Linux driver gives **direct I2C access to the ADV7842** from userspace, so most of the
  ADC configuration can be tested with the stock firmware before any FPGA work.
- Reverse engineering of the closed driver shows a **stock-firmware raw path** is plausible: the ADV7842 feeds the FPGA
  all 12 bits, the framestore keeps ~10, and frames read by explicit slot index bypass the driver's status images.
  Limits: 10 bits, and on the HDMI model either a sync donor signal or a 4-byte driver data patch (doc 11). The
  sync-donor routes also work on Windows with the stock signed driver (registry settings + hidden I2C KS property);
  the simplest donor is any HDMI source plugged into the card's HDMI input (doc 11 §14).
- PCIe Gen2 x1 (~400 MB/s usable) is enough for three 12-bit channels at 40–65 MSPS plus audio.

## Status

**Raw capture works on the stock driver and firmware (2026-11-19):** donor-free and patch-free via route E (doc 11 §19),
gapless, 3 × 10 bit at 40 MSPS (up to 100 MSPS for three channels, 160 MSPS for one), frames up to 2048×2048, plus the
card's line-in audio. Usable RF swing and the analog clamp: doc 12 §4.5; open items: doc 09. Nothing has been flashed. Two routes are documented: stock driver + firmware (doc 11, 10-bit,
no FPGA work) and a custom bitstream (doc 08, full 12-bit, gapless). See `docs/09-open-questions.md` for what must be verified
on real hardware first.

## Documentation index (`docs/`)

| # | File | Contents |
|---|------|----------|
| 01 | `01-goal-and-requirements.md` | What vhs-decode needs, target spec, non-goals |
| 02 | `02-hardware-overview.md` | Card family, FPGA part, ADV7842, codec, flash, auth chips, PCIe |
| 03 | `03-adv7842-raw-adc-path.md` | How to run the ADV7842 CP as a free-running raw ADC, register list, caveats |
| 04 | `04-firmware-and-flash-layout.md` | `.mwf` container format, flash map, MultiBoot/fallback, recovery model |
| 05 | `05-firmware-update-api.md` | SDK/ioctl path for backup and flashing, step-by-step procedure |
| 06 | `06-driver-and-register-map.md` | Linux driver structure, BAR0 register blocks, DMA descriptors, PCI IDs |
| 07 | `07-userspace-adv7842-access.md` | Private I2C ioctl; proof-of-concept plan with the stock bitstream |
| 08 | `08-custom-bitstream-plan.md` | From-scratch FPGA design: blocks, toolchain, pin mapping, throughput, risks |
| 09 | `09-open-questions.md` | Unverified assumptions and the experiments that resolve them |
| 10 | `10-references.md` | Source files, datasheets, external links |
| 11 | `11-stock-driver-raw-capture.md` | Raw ADC capture through the *stock* driver/bitstream: lib internals, hidden paths, recipes, limits |
| 12 | `12-test-tooling-and-next-steps.md` | `mwadc` test tool (Windows, Rust): bring-up and test plan, input characteristics, sample-rate choices, next steps |
| — | `data/` | Parsed firmware layout for all 22 cards, extracted MultiBoot header, first raw-capture plot |
| — | `../captures/` | Test captures: WAV + Audacity labels, README with findings, interactive viewer `clamp-scope.html` |

`mwadc/` is the Windows hardware test tool (Rust; build with `mwadc\scripts\build.cmd`, see doc 12).

`tools/` holds the small Python parsers used for the firmware analysis (`parse_mwf.py`, `bitparse.py`,
`bootdec.py`).

## Conventions

- Register notation for the ADV7842 follows ADI UG-214: `NAME, Addr <map> (<block>), Address 0xRR[bits]`.
  Map addresses are the default I2C 7-bit addresses programmed by the Linux driver (IO 0x20 → 0x40 8-bit, CP 0x22 → 0x44, SDP 0x48 → 0x90, AFE 0x26 → 0x4C, etc.); the Magewell FPGA may use different ones — see open questions.
- "Verified" means read from a datasheet, driver source, or decoded from a binary in this repo's analysis.
  "Speculation" is marked as such.
