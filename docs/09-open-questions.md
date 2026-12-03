# 09 — Open questions

What is still unknown, ordered by how much it can change the plan. Established results live in the topical docs
(capture: doc 11, tool: doc 12, analog: doc 13); remove a question here once it is answered and recorded there.

## Capture with the stock firmware

| # | Question | Why it matters | How to answer |
|---|---|---|---|
| Q1 | Does vhs-decode cope with ≈ 8.8-bit RF (clamp off, ≈ 444 of 1024 steps)? | Decides whether the bias mod (Q6) is needed | capture real VHS RF on Y and Pb with the clamp off, decode, compare with a reference capture |
| Q2 | Does a large or MHz signal move the clamp-off resting level, or interact with ADC0's bottom clamp (a trough every RF cycle)? Partly answered (doc 13 §9): composite video (sync + 4.43 MHz chroma) settles clamp-off as without a signal and is held cleanly by the clamp; a continuous RF carrier is still untested | All clamp tests so far used kHz tones | RF or a ≥ 1 MHz tone, clamp on and off, compare per-line wander and DC with doc 13 §3 |
| Q3 | Where is the ADC top in output codes (floor = 226 with offset A = 0x200)? | Confirms the ≈ 780-step clamp-on swing; picks the default offsets | offset A ≈ 0x11E, drive Y harder than the audio interface can, look for the flat top |
| Q4 | Input bandwidth and crosstalk between the Component jacks at MHz (breakout cable, connector, PCB). Crosstalk up to 4.4 MHz measured (doc 13 §9: Y → Pb −46 dB, Y → Pr −55 dB at 4.43 MHz); bandwidth and higher frequencies open | Two independent RF channels | fast-edge rise time at 100–160 MSPS (doc 13 §8); signal on one jack, look on the others |
| Q5 | S-video and CVBS inputs (Ain10/11/12): board filtering, clamp behaviour, swing | Raw S-video / composite capture on their own jacks | same tone tests as doc 13 with `--in1 svideo-y` etc. |
| Q6 | Bias network (doc 13 §7): AVDD, REFP/REFN and the pin's mid-scale voltage on the card; coupling-capacitor value and location | Full range on all channels with the clamp off | multimeter on the powered card; locate the series caps near the ADV7842; try one input |
| Q7 | Where do ADC1/ADC2 lose their LSB and gain their 2× scale: ADV7842 CP output or the FPGA framestore/matrix? Partly answered (doc 14 §1): the CP data on B/C equals A; a fixed 2·v − 1024 after the CP (likely FPGA) drops the LSB; no CP setting recovers it | Whether ADC1/ADC2 can be brought to 10 bits | other CP output modes / SDK colour formats, watching the odd-code share |
| Q8 | Can ADV7842 HPA_A/B (or INT via `MPU_STIM_INTRQ`) be driven over I2C, and is HPA wired to the HDMI connector's HPD pin? | A software-controlled switch, if the bias network ever needs one | toggle the bits, measure HDMI pin 19 |
| Q9 | Can the clamp-off settling (1–2 min after each run, doc 13 §3) be avoided, e.g. by leaving the clamp off between runs or a VBI-timed re-centring pulse? | Usable data from the start of a capture | capture with the clamp already off for minutes; prototype the pulse timing of doc 13 §6 |
| Q10 | Gain needed for VCR RF taps vs. the ≈ 1.6 V p-p jack range | External amplifier needed? | measure tap levels on the VCRs in use |
| Q14 | Rare stall: the card stops writing frames ("the card stopped delivering frames"). Seen once with DV RF while a Sony DSR-1500 changed mode. A sync-triggered driver reaction is unlikely (doc 11 §2: no interrupt path). Candidates: an ADV7842 reset by a ground/ESD transient (maps back at their defaults), an FPGA input writer or clock left stuck, or a mis-detected stall | A stall ends the capture | read the state dump the stream prints at a stall (doc 12 §2.5); toggle the deck's modes repeatedly with the signal pin open vs. connected, and through an isolation transformer |

## Hardware details

| # | Question | Why it matters | How to answer |
|---|---|---|---|
| Q11 | Can two ADCs select the same Ain pin, and does `PIXBUS_MSB_TO_LSB_REORDER` reach the FPGA lanes as predicted? | A 12-bit trick for one channel with the stock firmware (doc 11 §5) | ramp test with bus reversal, gains ×1 / ×0.25 |
| Q12 | Codec model (WM8731 or CL1026) behind the line-in. The driver drives a WM8731 at I2C 0x34 on version A boards and a new codec at 0x84 on version B (doc 15 §3) | Audio level and channel mapping | chip marking; a known signal on the line-in (`--audio`) |
| Q13 | Pro Capture DVI / Dual DVI / AIO (doc 15): does `arm` lock with VGA as the carrier input, which VGA colour is on Ain1/2/3, how do their analog front ends compare with the HDMI card's, and does the SDK list a Dual DVI's second FPGA as channel 1? | Support for those cards is untested | `mwadc-utils list` and `mwadc` on such a card |

## Assumptions taken as true (verify opportunistically)

- No other on-board chip must be initialised for the ADV7842 to run (it has its own 28.636 MHz crystal).
