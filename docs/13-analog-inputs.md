# 13 — Analog inputs: routing, clamp, usable swing, two RF channels, board options

Measured on two Pro Capture HDMI cards with the Component jacks of the breakout cable (2026-11-19/20), using audio tones
(1–15 kHz) from a USB audio interface and single-channel sweeps with the clamp on and off. kHz tones only so far: RF/MHz
behaviour is still open (doc 09).

## 1. Input network

ADI's reference network (datasheet Rev. B Table 3, UG-214 §6.2.1); the jacks behave like it, Magewell's exact parts are
not verified:

```
   jack ── 24 Ω ──┬── 0.1 µF ──┬── Ain pin ── mux ── clamp ── ADC
                 51 Ω          │
                 GND
```

- Jack impedance ≈ 75 Ω. Divider 51/(24+51) = 0.68, so the ADC's 1.1 V p-p range is ≈ 1.6 V p-p at the jack.
- AC-coupled: the coupling capacitor blocks DC, so something on the chip side must set the pin's DC level. That is
  the analog **voltage clamp**, or with the clamp off, the pin's own weak internal pull.

## 2. Input routing: jacks → ADCs → output fields

The ADV7842 has 12 analog input pins (Ain1–Ain12) and four ADCs. In the CP (component/graphics) path only ADC0, ADC1
and ADC2 are digitised and sent to the FPGA, as the CP's channels A/B/C on its 36-bit bus, so up to three jacks can be
captured at once. Each ADC has its own input switch, set in manual mode (AFE 0x02 bit 7): ADC0 = AFE 0x03[7:4],
ADC1 = AFE 0x03[3:0], ADC2 = AFE 0x04[7:4], ADC3 = AFE 0x04[3:0]; the switch code is the Ain number. `mwadc` sets
these switches from `--in1`…`--in3` (choosing the ADCs, doc 12 §2; unused ADCs are powered down) and refuses a pin no
free ADC can reach.

**Which ADC reaches which jack** (UG-214 Table 6; confirmed on the card for Ain4 and Ain6 by sweeping every code on
each ADC). Jacks follow ADI's reference wiring (UG-214 Table 7), which the driver uses:

| Jack | Pin | `--inN` name | ADC0 | ADC1 | ADC2 |
|---|---|---|---|---|---|
| Component Y (green) | Ain4 | `component-y` | ✓ | ✓ | ✓ |
| Component Pr (red) | Ain5 | `component-pr` | | ✓ | ✓ |
| Component Pb (blue) | Ain6 | `component-pb` | | | ✓ |
| S-video Y | Ain10 | `svideo-y` | ✓ | | |
| Composite (CVBS) | Ain11 | `composite` | ✓ | ✓ | |
| S-video C | Ain12 | `svideo-c` | | | ✓ |

Other pins (Ain1–3, 7–9: VGA and SCART on other boards) are not on this card's breakout. The Pro Capture DVI and AIO
have VGA on Ain1/2/3 (`vga-g` → ADC0, `vga-r` → ADC1, `vga-b` → ADC2; doc 15).

| Capture | Options |
|---|---|
| Component Y + Pr + Pb | `--in1 component-y --in2 component-pr --in3 component-pb` (ADC0/1/2) |
| S-video Y + C, plus composite | `--in1 svideo-y --in2 svideo-c --in3 composite` (ADC0/2/1) |
| Composite only | `--in1 composite` (ADC0; above 100 MSPS as Y16) |

**Output fields** (RG10 word, packed R:G:B = ADC2:ADC0:ADC1):

| ADC | RG10 bits | `export` file | Y16 |
|---|---|---|---|
| ADC0 | 10–19 | `adc0.s16` | yes (the only channel) |
| ADC1 | 0–9 | `adc1.s16` | — |
| ADC2 | 20–29 | `adc2.s16` | — |

ADC1 and ADC2 arrive with 2× scale and 9 bits (doc 11 §5), so the 10-bit channel is ADC0: put the most demanding
signal there. ADI's routing rules for its own decoders (CVBS/Y on ADC0, S-video C on ADC2) only matter for the SD
decoder; for raw capture only the reachability above counts.

**ADC3 cannot be captured.** It exists for SCART RGB: the SD decoder (SDP) digitises CVBS on ADC0 and R/B/G on
ADC1/ADC2/ADC3 and mixes them with the fast-blank signal (UG-214 Table 7, §6.9). The CP has only three channels (A/B/C =
ADC0–2) and the output bus carries 3 × 12 bits, so ADC3's samples never leave the chip on the path we capture; the SDP,
which does use it, outputs decoded video only.

## 3. The analog clamp

**Switch:** IO 0x30 bit 7. ADI documents it as `VOLTAGE_CLAMP_EN` only for the sibling ADV7604 (same register, same
0x88 reset value; its ESDP mode for VCR signals turns it off); on the ADV7842 it is undocumented, and measurement
confirms it works. It is one bit for all channels. mwadc and MISRC-GUI always capture with it off (doc 14 §5a); the driver default is on.

**Behaviour differs per channel** (graphics mode, `mwadc` recipe):

| Channel | Clamp on | Clamp off |
|---|---|---|
| ADC0 (Ain4, Component Y, green) | Bottom ("sync-tip") clamp: every trough is held at ≈ 244 steps above the ADC floor and the wave hangs upward from it (DC = trough + amplitude). Adds nothing measurable: residuals above 1 MHz and below 20 kHz and per-line wander equal the clamp-off values at every level tested. No drift | clean, settles to its resting level |
| ADC1, ADC2 (Pr/Pb; measured on ADC2 with Pb) | Mid-level clamp that keeps pushing on the signal: per-line wander and glitch bursts (median 46 samples, up to 1400), growing with level from the smallest signal tested (2.3 → 19 codes rms per line). Same with ADC0 silent, so not crosstalk. Too frequent to interpolate | clean, settles to its resting level |

**Clamp off, resting level.** The input does not float towards a rail. It relaxes exponentially (τ ≈ 25–30 s) to a fixed
resting point and stays there (7-minute run): ADC0 ≈ 222 steps above the ADC floor (≈ 22 % up the range, output code
≈ 445 with the default offsets, the same on both cards). ADC1/ADC2 also rest ≈ 20 % up their range (board-dependent). With
0.1 µF that time constant means an internal pull equivalent to ≈ 250 MΩ. Because `mwadc` restores the clamp after every
run, each clamp-off capture starts at the clamped level and needs 1–2 minutes to settle.

## 4. Terms and usable swing

Output-code numbers in this doc use the recipe of 2026-11-19 (offsets A 0x200, B/C 0x300, ×0.72 CP pre-gain). Since
`mwadc` 0.2 the pre-gain is bypassed and the default offsets map each ADC's full range onto ≈ 0..1022 (doc 14 §5); ADC
steps and swings below are unchanged.

- **ADC floor / top:** the lowest and highest input voltage the ADC can digitise (1024 steps apart, 10 bits kept).
- **Output codes 0–1023 are a window** onto those steps, slid by the CP offsets. With the default offsets ADC0's floor
  is at output code 226 (a loud tone with the clamp off goes flat exactly there), so the window shows the ADC from its
  floor to code 1023 and cuts off its top ~226 steps. Offset A ≈ 0x11E would map the ADC range onto 0–1023 (not done
  yet; the ADC top has not been observed directly).
- **Resting level:** analog (where the capacitor's charge settles), so offsets cannot move it relative to the ADC range.

Usable swing, in ADC steps out of 1024:

```
ADC range (1024 steps):  floor ─────────────────────────────── top
                         0     222                            1024

clamp off, any channel:  │◄─222─►●◄─222─►│                          ● = resting level
                         symmetric swing limited by the floor: ~444 steps

clamp on, ADC0 only:           244 ▲~~~~~~~~~~~~~~~~~~~~~~~~~▲ 1024
                         trough held at 244, wave grows upward: ~780 steps
```

| Mode | Swing | Bits |
|---|---|---|
| Clamp off, any channel (RF is symmetric around the resting point) | ≈ 444 steps (43 %) | ≈ 8.8 |
| Clamp on, ADC0 only | ≈ 780 steps (76 %; assumes the nominal 1024-step span) | ≈ 9.6 |

ADC1/ADC2 show half their ADC range at one output code per ADC step (2× scale, doc 11 §5); a clamp-off signal of
≈ 440 steps fits inside that at full resolution.

## 5. One or two RF channels

| Setup | ADC0 (Y) | ADC1/ADC2 |
|---|---|---|
| Clamp on | ≈ 780 steps, clean | disturbed: not usable |
| Clamp off (`mwadc` default) | ≈ 444 steps, clean | ≈ 440 steps, clean |
| Clamp off + short re-centring pulses in the VBI (§6) | pulses re-seat the trough (towards ≈ 780) | pulses pull towards mid-scale (towards the full range); disturbance only inside the pulses |
| Clamp off + bias network (§7) | full range | full range |

Today: one RF channel → `--clamp on`, RF on Component Y. Two channels (video + hi-fi audio, S-video Y + C) →
`--clamp off`, RF on Y (ADC0) and Pr (ADC1) or Pb (ADC2). Automatic selection from the inputs in use is planned.

## 6. Re-centring pulses (timing measured, not implemented)

Turning the clamp on briefly re-seats the DC level; done inside the RF's vertical blanking the disturbance would hit no
picture. Measured on the card: one I2C write takes 317 µs median (740 µs p99, the FPGA's I2C master), and the device
clock (the same as the frame timestamps) reads in 6 µs, so the shortest pulse is ≈ 0.32 ms and it can be placed to
≈ ±0.2–0.4 ms by busy-waiting on the device clock. The VBI is ≈ 1.3–1.6 ms. Earlier trials with untimed pulses: 2 ms
every 2 s was too short to hold the level; 20 ms every 1 s held it but each pulse stepped the DC by up to ~45 codes.

## 7. Board options

**Bias network (gives every channel the full range with the clamp off).** One resistor per input from the Ain side of
its coupling capacitor to a shared node at the ADC's mid-scale (CML ≈ 0.91 V), decoupled by 10 µF:

```
Ain side of each coupling cap ── 100 kΩ ──┐
Ain side of each coupling cap ── 100 kΩ ──┼── bias node ≈ 0.91 V ── 10 µF ── GND
Ain side of each coupling cap ── 100 kΩ ──┘        │
                                          divider from AVDD 1.8 V (2 × 100 kΩ), or between REFP and REFN (2 × 220 kΩ)
```

- 47–100 kΩ beats the ≈ 250 MΩ internal pull by thousands, so the resting point lands at the bias voltage; with 0.1 µF
  that is a 16–34 Hz high-pass, harmless for RF.
- Bias source on the card: half the ADV7842's 1.8 V analog supply (simplest; 0.90 V, ≈ 10 codes off-centre, the 10 µF
  filters supply noise), or the midpoint of REFP/REFN (tracks the ADC's mid-scale exactly; ≈ 1 µA load). Avoid the
  FPGA's DDR termination voltages and unfiltered digital rails; an external source is blocked by the coupling capacitor.
- Signal integrity: the RF's source impedance at the pin is ≈ 16 Ω, so 100 kΩ in parallel and its noise do not matter;
  crosstalk through the shared node is ≈ −150 dB at 1 kHz, less at RF. Use a ceramic capacitor.
- Normal use with the stock driver keeps working: ADC1/ADC2 clamp to mid-scale, the point the bias pulls to; on Y the bias
  moves the clamped black level by ≈ 0.8 mV per 64 µs line (under one code), reset by the clamp every line. No switch
  needed. If one is wanted, put it in the bias branch, not the signal path; candidate control lines (unverified): the
  ADV7842's I2C-controllable hot-plug outputs (HPA_A/B), possibly wired to the HDMI connector's HPD pin.
- Before soldering: measure AVDD, REFP and REFN on the powered card (the REFP/REFN average is the target) and locate the
  three coupling capacitors on the Component traces near the ADV7842.

**Larger coupling capacitor** (alternative if the clamp must stay on): 10–22 µF makes the clamp act as a very slow DC
restore averaged over hundreds of lines; the disturbance inside each clamp action remains.

**Filtering the test source.** A passive low-pass costs level into 75 Ω: 100 Ω in series plus 100 nF across the jack
gives ≈ 37 kHz first order at ≈ −7 dB, enough to clean up audio-interface images. Setting the interface to 192 kHz moves
its images further up.

## 8. Bandwidth and other inputs

- Path: RCA → breakout cable → HD15 plug → card → network above → Ain pin → internal anti-alias filter (off in the
  recipe; lowest setting ~10–17 MHz) → ADC.
- The HD15 connector and breakout carry VGA/component video at 100–200 MHz pixel clocks; the Component inputs feed the
  170 MHz graphics digitizer and must pass HD component video (~30 MHz luma). No low-pass near VHS RF frequencies is
  expected. Measured so far: flat to at least ~1 MHz. Cheap test without a generator: a fast logic edge (GPIO through an
  attenuator, ≈ 0.5 V) captured at 100–160 MSPS; bandwidth ≈ 0.35 / rise time.
- Crosstalk between jacks at MHz (breakout conductors) is the more likely limit for two RF channels; not measured yet.
- **S-video and CVBS jacks** (routing in §2) are untested: the board may filter these SD inputs (their idle noise is
  lower, 0.6 vs 1.5 codes), and their clamp behaviour may differ. A mini-DIN → 2 × RCA adapter into the Component Y
  and Pr jacks avoids both questions for raw S-video capture.

## 9. First real signal: composite video on Component Y (2026-11-20)

A DVD player's composite output (PAL, 75 Ω) on the Component Y jack of board 0, ADC0 = Ain4, 40 MSPS, default
offsets (A 0x18F), gain 1.0, AA off. Sessions `20261120-151403` (clamp off, just armed), `-151608` (clamp off, 90 s
settle), `-151755` (clamp on).

| | Clamp off, fresh | Clamp off, 90 s settled | Clamp on |
|---|---|---|---|
| Sync tip (code) | 207, drifting down | 151 | 207.9, constant |
| Blanking (code) | 402 | 344 | 402.5 |
| Sync amplitude | 195 codes | 193 codes | 195 codes |
| Blanking sd over 2–3 s | 1.3 | 1.6 | 0.39 |
| Line-to-line blanking change, rms | 0.41 | 0.40 | 0.39 (max 2.4 over 29 000 lines: no jumps) |
| Extremes (saturated chroma) | 101 … 1022 | 92 … 926 | 133 … 953 |

- **Waveform:** correct PAL: line period 2559.8 samples (15.626 kHz), half-line equalising pulses, burst at 4.43 MHz
  (+40 dB over the noise floor); a 1 V p-p video signal spans ≈ 600 codes from sync tip to peak white (≈ 9.2 bits).
- **Input full scale:** 0.3 V of sync = 195 codes, i.e. ≈ 650 codes/V, so 1024 codes ≈ **1.57 V p-p** at the jack
  (`range=normal`; assumes the player's nominal 300 mV sync into 75 Ω).
- **Clamp off with a large MHz signal:** the level keeps settling (−56 codes in 90 s, a slow exponential-looking drift
  like the no-signal settling of §3; the no-signal rest of this pin was not measured in the same session); no rail collapse and no change in sync amplitude. Settled mean 364, blanking 344.
- **Clamp on:** on composite it behaves as the sync-tip clamp it is designed to be: tip held to 0.1 code, the cleanest
  blanking of the three. None of the clamp-on jumps of doc 14 §5a appeared (2 s).
- **Crosstalk** Y → Pr/Pb (jacks idle, coherence-weighted): at 15.6 kHz −81/−73 dB, 1 MHz −68/−65 dB, 4.43 MHz
  −55/−46 dB. Pb (adjacent to Y on ADC2) picks up the most.
- **Driver detection:** a real sync on Y is detected by the stock driver when Component is selected (864 × 625, 25 Hz),
  which leaves the CP in interlaced mode; the recipe now clears it (doc 11 §3).
