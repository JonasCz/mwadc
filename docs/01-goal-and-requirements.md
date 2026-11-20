# 01 — Goal and requirements

## Goal

Turn a stock Magewell Pro Capture (HDMI / AIO family, Artix-7 + ADV7842) into a PCIe device that streams
**raw, unprocessed ADC samples** of the analog inputs continuously to host RAM, for software demodulation by
vhs-decode / hifi-decode / cvbs-decode.

Hard constraints set for this project:

- **No hardware modification** of the card (no soldering, no external timing/clock inputs, no probing needed for
  normal operation). The only external connections are the existing bracket inputs.
- **Reversible**: the original Magewell firmware must be backed up and restorable over PCIe.
- Prefer the **highest possible sample rate, bit depth and channel count** the hardware allows (the user's stated
  preference is a from-scratch FPGA design rather than reusing Magewell's pipeline).

## What vhs-decode needs (from the project wiki, RF Capture Hardware page)

| Signal | Bandwidth of interest | Minimum useful rate | Comfortable rate |
|---|---|---|---|
| VHS/Betamax/Video8 video FM RF | ~1–10 MHz (luma carrier 3.8–4.8 MHz PAL, sidebands to ~7 MHz; S-VHS higher) | 20 MSPS 8-bit | 28–40 MSPS, 8–12 bit |
| HiFi audio FM RF | 1.3–1.8 MHz carriers | ~10 MSPS | 20 MSPS |
| Linear / baseband audio | 20 kHz | 48 kHz 16-bit | 48–96 kHz 24-bit |
| CVBS (composite) for cvbs-decode | 0–6 MHz | 28.6 MSPS | 40 MSPS |

Reference devices today: CX2388x PCIe cards (`cxadc`, 8-bit 28.6–54 MSPS), Domesday Duplicator (10-bit 40 MSPS,
FX3+FPGA), MISRC (2×12-bit 40 MSPS via hsdaoh/MS2130). Important property shared by the good ones: continuous,
gap-free streaming with **drop detection** (sequence numbers/CRC per block).

## Target specification for this card

- 2–3 synchronous channels, 12-bit, 40–65 MSPS (ADV7842 ADCs A/B/C in CP graphics mode).
- 2 audio channels, 48 kHz, from the on-board codec (WM8731 or CL1026 per driver strings), hardware-synchronous
  with the sample clock.
- Sample clock derived entirely from the ADV7842's own crystal via its free-run timing generator (no external sync).
- PCIe Gen2 x1 DMA with per-block sequence counter; host receives one flat stream per channel (or interleaved) that
  vhs-decode can read directly (8/16-bit PCM-style raw files, FLAC-able).

**Stock-firmware reality (measured 2026-11-19, doc 12 §4.5):** 3 channels × 10-bit RG10, gapless at 40 MSPS (up to
100 MSPS for 3 channels, 160 MSPS for one in Y16). Usable RF swing on an unmodified card: ≈ 780 of 1024 steps on Y
with the clamp on (only one channel usable that way), or ≈ 444 steps on every channel with the clamp off (two or three
RF channels, ≈ 8.8 bits). The §4.3 bias network would give the full range on all channels with the clamp off.

## Non-goals (for now)

- USB-based solutions (documented separately in the original research; out of scope here).
- Keeping Magewell's HDMI capture function alive in the custom bitstream.
- Using the ADV7842 SDP (composite decoder) path — it has no raw output.
