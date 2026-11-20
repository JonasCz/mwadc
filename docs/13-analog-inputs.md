# 13 — Analog inputs: clamp, usable swing, two RF channels, board options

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

## 2. The analog clamp

**Switch:** IO 0x30 bit 7. ADI documents it as `VOLTAGE_CLAMP_EN` only for the sibling ADV7604 (same register, same
0x88 reset value; its ESDP mode for VCR signals turns it off); on the ADV7842 it is undocumented, and measurement
confirms it works. It is one bit for all channels. `mwadc capture --clamp on|off`; the driver default is on.

**Behaviour differs per channel** (graphics mode, `mwadc` recipe):

| Channel | Clamp on | Clamp off |
|---|---|---|
| ADC0 (Ain4, Component Y, green) | Bottom ("sync-tip") clamp: every trough is held at ≈ 244 steps above the ADC floor and the wave hangs upward from it (DC = trough + amplitude). Adds nothing measurable: residuals above 1 MHz and below 20 kHz and per-line wander equal the clamp-off values at every level tested. No drift | clean, settles to its resting level |
| ADC1, ADC2 (Ain5/6, Pb/Pr) | Mid-level clamp that keeps pushing on the signal: per-line wander and glitch bursts (median 46 samples, up to 1400), growing with level from the smallest signal tested (2.3 → 19 codes rms per line). Same with ADC0 silent, so not crosstalk. Too frequent to interpolate | clean, settles to its resting level |

**Clamp off, resting level.** The input does not float towards a rail. It relaxes exponentially (τ ≈ 25–30 s) to a fixed
resting point and stays there (7-minute run): ADC0 ≈ 222 steps above the ADC floor (≈ 22 % up the range, output code
≈ 445 with the default offsets, the same on both cards). Pb/Pr also rest ≈ 20 % up their range (board-dependent). With
0.1 µF that time constant means an internal pull equivalent to ≈ 250 MΩ. Because `mwadc` restores the clamp after every
run, each clamp-off capture starts at the clamped level and needs 1–2 minutes to settle.

## 3. Terms and usable swing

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

## 4. One or two RF channels

| Setup | ADC0 (Y) | ADC1/ADC2 (Pb/Pr) |
|---|---|---|
| Clamp on | ≈ 780 steps, clean | disturbed: not usable |
| Clamp off (`mwadc` default) | ≈ 444 steps, clean | ≈ 440 steps, clean |
| Clamp off + short re-centring pulses in the VBI (§5) | pulses re-seat the trough (towards ≈ 780) | pulses pull towards mid-scale (towards the full range); disturbance only inside the pulses |
| Clamp off + bias network (§6) | full range | full range |

Today: one RF channel → `--clamp on`, RF on Component Y. Two channels (video + hi-fi audio, S-video Y + C) →
`--clamp off`, RF on Y and Pb (or Pr). Automatic selection from the inputs in use is planned.

## 5. Re-centring pulses (timing measured, not implemented)

Turning the clamp on briefly re-seats the DC level; done inside the RF's vertical blanking the disturbance would hit no
picture. Measured on the card: one I2C write takes 317 µs median (740 µs p99, the FPGA's I2C master), and the device
clock (the same as the frame timestamps) reads in 6 µs, so the shortest pulse is ≈ 0.32 ms and it can be placed to
≈ ±0.2–0.4 ms by busy-waiting on the device clock. The VBI is ≈ 1.3–1.6 ms. Earlier trials with untimed pulses: 2 ms
every 2 s was too short to hold the level; 20 ms every 1 s held it but each pulse stepped the DC by up to ~45 codes.

## 6. Board options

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
- Normal use with the stock driver keeps working: Pb/Pr clamp to mid-scale, the point the bias pulls to; on Y the bias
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

## 7. Bandwidth and other inputs

- Path: RCA → breakout cable → HD15 plug → card → network above → Ain pin → internal anti-alias filter (off in the
  recipe; lowest setting ~10–17 MHz) → ADC.
- The HD15 connector and breakout carry VGA/component video at 100–200 MHz pixel clocks; the Component inputs feed the
  170 MHz graphics digitizer and must pass HD component video (~30 MHz luma). No low-pass near VHS RF frequencies is
  expected. Measured so far: flat to at least ~1 MHz. Cheap test without a generator: a fast logic edge (GPIO through an
  attenuator, ≈ 0.5 V) captured at 100–160 MSPS; bandwidth ≈ 0.35 / rise time.
- Crosstalk between jacks at MHz (breakout conductors) is the more likely limit for two RF channels; not measured yet.
- **S-video and CVBS jacks** reach the same ADCs through the mux (`--adc0 yc-y`, `cvbs`, …) but are untested: the board
  may filter these SD inputs (their idle noise is lower, 0.6 vs 1.5 codes), and their clamp behaviour may differ. A
  mini-DIN → 2 × RCA adapter into the Component Y and Pb jacks avoids both questions for raw S-video capture.
