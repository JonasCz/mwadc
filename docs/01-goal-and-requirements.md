# 01 — Goal and requirements

## Goal

Use a stock Magewell Pro Capture HDMI (Artix-7 + ADV7842) as a PCIe digitizer that streams **raw, unprocessed ADC
samples** of its analog inputs to host RAM, for software demodulation by vhs-decode / hifi-decode / cvbs-decode.

Constraints:

- Stock Magewell driver and firmware, nothing flashed, no driver patch; works with the signed Windows driver.
- No external timing or sync signal; the only connections are the signals to capture.
- Prefer the largest sample rate, bit depth and channel count the hardware allows, with gap-free streaming and drop
  detection.

## What vhs-decode needs (from the project wiki, RF Capture Hardware page)

| Signal | Bandwidth of interest | Minimum useful rate | Comfortable rate |
|---|---|---|---|
| VHS/Betamax/Video8 video FM RF | ~1–10 MHz (luma carrier 3.8–4.8 MHz PAL, sidebands to ~7 MHz; S-VHS higher) | 20 MSPS 8-bit | 28–40 MSPS, 8–12 bit |
| HiFi audio FM RF | 1.3–1.8 MHz carriers | ~10 MSPS | 20 MSPS |
| Linear / baseband audio | 20 kHz | 48 kHz 16-bit | 48–96 kHz 24-bit |
| CVBS (composite) for cvbs-decode | 0–6 MHz | 28.6 MSPS | 40 MSPS |

Reference devices: CX2388x PCIe cards (`cxadc`, 8-bit 28.6–54 MSPS), Domesday Duplicator (10-bit 40 MSPS), MISRC
(2 × 12-bit 40 MSPS).

## What the card delivers (measured, docs 11 and 13)

- 3 synchronous channels × 10 bits (ADC1/ADC2 effectively 9), gapless, 40 MSPS exactly; up to ~100 MSPS for three
  channels, 160 MSPS for one.
- Frames up to 2048 × 2048 samples (≈ 10 per second at 40 MSPS), each slot read with skip/tear detection.
- The card's analog line-in (48 kHz, 24 bit) alongside, on the same device clock.
- Usable RF swing on an unmodified card: ≈ 780 of 1024 steps on Component Y with the clamp on (one channel), or
  ≈ 444 steps on every channel with the clamp off (two or three RF channels, ≈ 8.8 bits). A small board change (bias
  network, doc 13 §6) would give the full range on all channels.
- 12 bits per channel would need a custom FPGA bitstream (the ADV7842 delivers 12; the stock framestore keeps 10).

## Non-goals

- USB capture devices.
- The ADV7842 SDP (composite decoder) path: it has no raw output.
