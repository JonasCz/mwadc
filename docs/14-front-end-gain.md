# 14 — Front end: gains, offsets, analog range, anti-alias filters

Measured on the card (board 0) on 2026-11-20 with audio tones from the Focusrite into Component Y (ADC0) and Pb
(ADC2), using `--set` register writes on top of the capture recipe. These results set the recipe defaults since
`mwadc` 0.2 and the calibration math (doc 12 §6). Scripts and per-run summaries of the measurement were kept outside
the repo; the numbers below are the results.

## 1. The data path (all channels, measured)

```
x = adc10 − z,  z ≈ 398        ADC floor at x = −398, top at x = +624; the same on A, B and C
G = gain × pregain             gain = X_GAIN/256; pregain = CP 0x40 (1.7 format) if CP 0x3E[2] = 1, else 1
                               the product saturates at ≈ 4
A:   out = clamp(OFF_A + G·x, 0, 1023)
B/C: out = clamp(2·(OFF_BC + G·x) − 1024, 0, 1022)     (even codes only)
```

- Re-checked 2026-11-28 (board 0, a loud RF signal on Component Y clipping both rails, clamp off, gains 0.75 /
  0.375 so the rails land inside the output): the rails sit at x ≈ −398 and ≈ +623.5 (adc10 ≈ 0 and ≈ 1022) on
  ADC0, ADC1 and ADC2 alike, with Y on all three at once or on one ADC alone. The ADC range is the whole 10-bit ADC.
- With gain 0 the output is exactly OFF (A) or 2·OFF − 1024 (B/C).
- The offset is added after the gain. A gain change pivots the output around code OFF, which is analog level z
  (≈ 39 % up the ADC range), not around the resting level. With the clamp off, Y rests ≈ 90–100 codes below z, so its
  DC moves whenever the gain changes.
- The B/C data inside the CP is identical to A. The 2·v − 1024 step (missing LSB, 2× scale; doc 11 §5) happens after
  the CP, most likely in the FPGA, and no gain or CP_PREC setting recovers the LSB. Gain 0.5 puts B/C on A's scale:
  the full ADC range at 9 bits.

## 2. CP gain (A_GAIN/B_GAIN/C_GAIN, CP 0x73–0x76, 2.8 fixed point)

**It acts on the 12-bit ADC data, before the 12 → 10-bit cut**, so a gain above 1 adds real resolution, up to 12 bits
over a quarter of the range:

- On clean inputs every code between the minimum and maximum is used at every gain, with odd codes at ≈ 50 %.
- At a total gain of 4 there are 33 distinct codes with no gaps, and each mod-4 class holds exactly 25 %.

| Gain | 0.25 | 0.5 | 1 | 1.5 | 2 | 3 | 3.996 |
|---|---|---|---|---|---|---|---|
| ADC0 noise, codes rms (clean input) | 0.31 | 0.42 | 0.67 | 0.87 | 1.15 | 1.68 | 2.24 |
| Tone amplitude, relative to gain 1 | | 0.50 | 1.00 | 1.50 | 2.01 | | 4.05 |

- The noise is ≈ 0.56 × gain codes rms, i.e. ≈ 0.78 ADC10 LSB of analog noise.
- Clipping is clean saturation with no wrap-around: A stops at 1023, B/C at 1022 or 0.
- The total gain (gain × pregain) is capped at ≈ 3.9–4.

**Register writes:**

- 0x73 alone does nothing. Each channel's value latches on its second byte: A on 0x74, B on 0x75, C on 0x76.
- Offsets (0x77–0x7A) also latch per pair: A = 0x77 then 0x78, B = 0x78 then 0x79, C = 0x79 then 0x7A. Doc 11 §5's
  "only in one 4-byte transfer" is too strict.
- `mwadc` still writes each set as one 4-byte block, so the three channels change together. The driver polls the CP
  at 0x44 while the recipe runs.

## 3. Other gain-like registers

**AFE 0x0C[4:0]: real analog gain** (undocumented, roughly binary-weighted). Bits 5 and 7 do nothing.
Sensitivity ≈ 0.531 + 0.0151 × code:

| Value | 0x1F (ADI) | 0x1E | 0x1D | 0x1B | 0x17 | 0x0F | 0x0D | 0x00 |
|---|---|---|---|---|---|---|---|---|
| Sensitivity | 1.000 | 0.984 | 0.967 | 0.944 | 0.879 | 0.758 | 0.724 | 0.531 |

- At 0x00 the noise in codes barely drops (0.73 → 0.55) while the signal halves, so the input-referred noise is
  ≈ 1.7× higher. That and an output beyond what a scaled ADC could produce show the gain is analog.
- 0x00 gives ≈ 1.65–1.9× more input range, then compresses softly before the ADC rails.
- The DC rest moves by about +44 codes, so a calibration taken at one setting does not apply to the other. `mwadc`
  keys the stored calibration by this value.
- `mwadc` exposes it as `range = normal` (0x1F) or `wide` (0x00), or raw as `afe_gain` (0–31).
- Inputs above ≈ 1.4× full scale overload the pins at any setting and disturb the other channels.

**AFE 0x12: not a gain.** Keep ADI's 0x63.

- Bits 6:5 must both be 1 for 12-bit ADC data. With 0x03, 0x23 or 0x43 only every 4th code appears at gain 4.
- Bit 7 (0xE3, or the HDMI value 0xFB) adds ≈ 1.5× noise.

**CP 0x3E[2] / CP 0x40: purely digital pre-gain**, multiplied with the manual gain (1.7 format: 0x80 = 1.0).

| CP 0x40 | 0x40 | 0x5C | 0x80 | 0xC0 | 0xFF |
|---|---|---|---|---|---|
| Measured pre-gain | 0.500 | 0.719 | 1.000 | 1.497 | 1.99 |

- ADI's graphics value (0x3E = 0x04, 0x40 = 0x5C, ×0.72) does not move the analog rails. It only shrinks the ADC range
  to 734 output codes.
- `mwadc` bypasses it (0x3E = 0x00, as ADI's own settings sheet also lists). It duplicates the manual gain and hides
  the cap, so it is not exposed.

**No effect or not useful:**

- **CP manual clamp values (0x6C–0x70):** no effect with the recipe's 0x6C = 0xE0, but see §3a.
- **CP_PREC (0x77[7:6]):** 11 gives a 12-bit CP output, of which the FPGA keeps the top 10. 10 gives 8 bits. Keep 11.
- **Noise-shaped truncation (CP 0x36[5]):** acts only with CP_PREC = 00, and the effect is negligible.

## 3a. The pivot z is the digital fine clamp value (CP 0x6C[4])

Measured 2026-11-28 (board 0, an RF signal on Component Y into all three ADCs, clamp off, each case between two
baseline captures because the signal's mean drifts by up to ±30 steps). CP 0x6C bit 4 is marked reserved in UG-214
(register default 0x10). It decides whether the manual clamp values CLMP_A/B/C (0x6C[3:0]–0x70, 12-bit, subtracted
before the gain, UG-214 §10.2) are used:

| CP 0x6C | CLMP_A/B/C | Mean x, relative to the baseline (0x6C = 0xE0, values 0) |
|---|---|---|
| 0xC0 (manual, bit 4 = 0) | 0 | +0 (ignored) |
| 0xC2 / 0xE2 (bit 4 = 0) | 0x200 | +0 (ignored, frozen or not) |
| 0xD0 (manual, bit 4 = 1) | 0 | **+400** |
| 0xF0 (manual, frozen, bit 4 = 1) | 0 | **+400** |
| 0xD2 (manual, bit 4 = 1) | 0x200 | **+272** (= 400 − 0x200/4) |

- The shifts are identical on A, B and C, scale with the gain (checked at 0.5 and 1.0), and leave the signal's
  amplitude unchanged: a pure subtraction before the gain.
- So with bit 4 = 0 (the recipe since 0.2, and the 0x6C/0x6D latch order does not matter) the CP subtracts a fixed
  internal value of ≈ 1592–1600 in 12-bit terms, which is the z ≈ 398 of §1. With bit 4 = 1 and CLMP = 0 nothing is
  subtracted: x = adc10, so the gain pivots around ADC code 0 and the output is OFF + G·adc10 (A).
- CLMP is a pre-gain offset in 12-bit ADC units, so it can choose which part of the ADC range a high gain zooms into
  without touching the post-gain offset. Since 2026-11-28 `mwadc` uses it as the **centre**: CLMP = centre, and the
  post-gain offsets are fixed at A 512, B/C 768, so out = 512 + k·G·(adc10 − centre/4) (k = 1 on A, 2 on B/C). The
  defaults (centre 0x800 = 512, gain 1.0 / 0.5) output the raw ADC code; verified on the card.
- Auto (0x00, 0x10) and frozen-auto (0x30) gave the baseline as well.
- Rails, confirmed the same day with the RF clipping both ADC rails (0x6C = 0xD0, CLMP = 0): the ADC floor reads
  adc10 ≈ 1.3–2 and the top ≈ 1022.7–1023 on A, B and C, so x = adc10 with no pivot. At gain 1 / offset 0 (A) and gain
  0.5 / offset 512 (B/C) the output is the raw ADC: 2..1023 on A, 2..1022 on B/C. The baseline (bit 4 = 0) in the same
  session put the rails at x = −398.7 / +622.7, so the built-in clamp value is ≈ 400 (≈ 0x640 in 12-bit).

## 4. Anti-alias filters (AFE 0x05[2:0], 0x06[5], 0x07[7:5])

- They work on this path, and each ADC's enable is independent.
- The in-band 1 kHz amplitude is unchanged to 0.1 %.
- The 10 MHz setting rolls off gently. Measured on the Focusrite's 1–12 MHz noise:

  | Frequency | 4 MHz | 6 MHz | 8 MHz | 11 MHz |
  |---|---|---|---|---|
  | 10 MHz setting | −0.5 dB | −1.1 dB | −2.2 dB | −3.0 dB |
  | 16 MHz setting | | | −1.6 dB | −1.2 dB |
  | 27 MHz setting | | | ≤ −0.5 dB | |

- Settings of 41 MHz and above are indistinguishable from off below 20 MHz.
- The ADC's own white noise floor is unchanged, because it is added after the filter.
- Writes: 0x05 enables, 0x06[5] = HIGH_BW[1], 0x07[7] = HIGH_BW[0], 0x07[6:5] = PROG_BW. Keep 0x07[4:0] = 0x1F.

Idle-input spurs (measured 2026-12-01, both Pro Capture HDMI cards, all ADCs):

- A comb at exactly 5 MHz / 11 = 454.545 kHz (2.2 µs), locked to the card clock, strongest at harmonics 11–14
  (5–6.4 MHz) and 23–26 (10.5–11.8 MHz), only ≈ 0.07 LSB RMS. 5 MHz = PAL line rate × 320.
- A free-running regulator line near 531/536 kHz that differs per card.
- With the low-pass on (any corner, 10 or 145 MHz) the spurs are ≈ 15 dB louder and the noise floor is unchanged,
  and their aliases from 57–62 MHz survive a 10 MHz corner: they enter at or after the filter stage. Low-pass off
  gives the cleanest idle spectrum.
- Removing the comb in software was judged not worth it.

There is no hardware high-pass beyond the AC coupling. With the clamp off, 20 Hz is −0.7 dB, probably from the
Focusrite. With the clamp on, the clamp acts as a nonlinear DC restore:

| | 20 Hz | 100 Hz | 1 kHz |
|---|---|---|---|
| Clamp on | 25 % amplitude, THD −22 dB | THD −16 dB | THD −41.5 dB |
| Clamp off | | | THD −53 dB |

With the clamp on, ADC0 also shows rare jumps (up to 72 codes at gain 2, 9 in 0.3 s) that never occur with the clamp
off.

## 5. Defaults since `mwadc` 0.2 (superseded by the centre, §3a)

| Register | Value | Effect |
|---|---|---|
| CP 0x3E | 0x00 | pre-gain bypassed |
| CP 0x73–0x76 | D0 02 00 80 | gain A 1.0, B/C 0.5 (B/C on A's scale) |
| CP 0x77–0x7A | D8 FB 22 C8 | offsets A 0x18F, B/C 0x2C8: each channel's whole ADC range onto ≈ 0..1022 |
| AFE 0x0C | 0x1F | normal input range |
| AFE 0x12 | 0x63 | 12-bit ADC data |
| AFE 0x05 low bits | 0 | anti-alias filters off |

Output codes from earlier captures (doc 13: rest ≈ 445, floor at 226) used the old offsets (A 0x200, B/C 0x300) and the
×0.72 pre-gain, so they are not comparable with captures from 0.2 on. With the new defaults the ADC floor sits at
output code ≈ 0 on every channel.

## 5a. Clamp on: known problems

With the clamp on, ADC0 is not clean, even though the clamp holds its trough near the bottom and gives the largest
swing (≈ 780 steps):

- **Low-frequency distortion.** The clamp re-seats the DC level on the signal itself, so it acts as a nonlinear DC
  restore:

  | | 20 Hz | 100 Hz | 1 kHz |
  |---|---|---|---|
  | Clamp on | 25 % amplitude, THD −22 dB | THD −16 dB | THD −41.5 dB |
  | Clamp off | | | THD −53 dB |

- **Jumps.** Rare steps in ADC0's level, up to 72 codes at gain 2 (9 events in 0.3 s), which never occur with the clamp
  off. Not yet characterised (cause, rate against signal level, whether RF content triggers them). None in 2 s of
  composite video (doc 13 §9).
- **ADC1/ADC2** get a mid-level clamp that keeps pushing on the signal, with per-line wander and glitch bursts (doc 13
  §3).

So the clamp is off for RF capture; the option to turn it on was removed from mwadc and the C API.

### Analog alternatives to the clamp (checked 2026-11-28)

Looking for a way to centre the input in the analog domain without the clamp's distortion. Board 0, an RF signal
on Component Y (172..667, not clipping), 20 s `calibrate --no-save` runs (resting level from the per-frame means):

| Setup | ADC level of the mean | Fit residual |
|---|---|---|
| Y on ADC0, clamp off | 413 | 0.12 |
| Y on ADC0, clamp on | 407 | 0.79 |
| Y on ADC0, clamp on, CP 0xC6 = 0x10, 0xC7 = 0x01 (clamp window start/duration, UG-206) | 411 | 0.15 |
| Y on ADC0, clamp on, CP 0xC7 = 0xFF | 407 | 0.41 |
| Y on ADC1, clamp off / on | 381 / 391 | 0.11 / 1.17 |
| Y on ADC2, clamp on | 400 | 0.34 |
| clamp off, IO 0x30 = 0x00 (bit 3, CURRENT_CLAMP_EN in the ADV7604) | same as 0x08 | |

- With this source the clamp hardly moves the DC level, on any ADC: the level is set by the source and the input
  network, not by a register. No documented register sets a clamp target or an input bias (UG-214 §6.2.2: clamping
  "does not require user programming"; the current clamps are SDP-only).
- The clamp window registers have no visible effect on the level; IO 0x30 bit 3 has none either.
- Routing one pin to several ADCs with the clamp on clamps it several ways at once (ADC0 and ADC1/2 have different
  targets): avoid it in clamp tests.
- What is left: the digital offset (§3a), re-centring pulses (doc 13 §6), or a bias network on the board (doc 13 §7).
  Not swept yet: the undocumented AFE registers 0x01, 0x07[4:0], 0x0D–0x11 (a bias change would need ≥ 30 s per step,
  as the input settles with τ ≈ 28 s).

### Undocumented AFE registers: an analog input offset (2026-11-28)

Single-bit sweep of AFE 0x01, 0x07, 0x0D–0x13 and CP 0xC5 on board 0, inputs idle (Y/Pr/Pb resting at raw ADC
≈ 390/415/370), clamp off, each write held 6–30 s while streaming and then restored. Defaults read while capturing:
0x07 = FF, 0x0D = 13, 0x0E = 00, 0x0F = 90, 0x10 = 30, 0x11 = 82, 0x13 = 00.

- **AFE 0x11[1:0]: input offset**, 2-bit, the same on all three ADCs, instant, no settling, noise unchanged:

  | 0x11[1:0] | 00 | 01 | 10 (default) | 11 |
  |---|---|---|---|---|
  | Shift (raw ADC codes, 0x0C = 0x1F) | +118 | +59 | 0 | −60 |

  At AFE 0x0C = 0x00 the 00 step is +62 (ratio 0.525 ≈ the 0.531 sensitivity), so it is added **before the analog
  gain**: an input-referred analog DC shift. 00 puts the idle inputs at ≈ 508/533/488, near mid-scale. Bits 7:2 do
  nothing. Checked with a 1 kHz sine on Y, toggling 0x11 live while streaming (inputs drift after each arm, so
  separate captures cannot be compared):

  | | 0x11 = 82 (default) | 0x11 = 80 (00) |
  |---|---|---|
  | AFE 0x0C = 0x00, unclipped: min / max / mean / rms | 120–130 / 774–784 / 443–453 / 218 | 185–188 / 840–844 / 509–512 / 218 |
  | AFE 0x0C = 0x1F, clipping: ADC rails | 2 / 1023 | 2 / 1023 |
  | THD (unclipped, separate captures) | −22.5 dB | −22.9 dB |

  The waveform moves as a whole with the amplitude unchanged, the ADC rails stay put (only which side clips
  changes), and the distortion is the same. `mwadc` exposes it as `input_offset` (+120/+60/0/−60, default +120) and the
  GUI as "Input offset" under the analog front end. The −22 dB THD is the test tone itself, which was too loud for the
  input (≈ 1.1× full scale at the pin, strong H2); see doc 13 §8 on the Focusrite's out-of-band noise.
- **AFE 0x0F[7:4]: a reference / full-scale trim** (scales about mid-scale, slightly per ADC): 0x1 ≈ +39 %, 0x5
  ≈ +17 %, 0x9 (default) 0, 0xD ≈ −13 %, 0xF ≈ −18 % (estimated from the idle shifts); bit 7 = 0 gives odd per-ADC
  values. Bits 3:0 shift by ≤ 5 codes.
- **AFE 0x0E bits 4, 5, 7**: large, per-ADC, partly slow shifts (bit 7 ≈ −340): test or bias modes, leave at 0.
- **AFE 0x01 bits 3, 5, 6, 7**: break the ADC data (front-end power-downs); bits 0–2 ≤ 5 codes.
- AFE 0x0D, 0x07[4:2], 0x13: small effects in the 6 s holds that did not reproduce in 30 s holds (the inputs' own
  drift); AFE 0x10, 0x12 low bits, 0x11[7:2], CP 0xC5: no effect.

## 5b. Effective bits

These figures are derived from the measured analog noise, ≈ 0.56 ADC10 LSB rms (the slope of noise against gain at
high gain, where quantisation no longer matters), and the quantisation step each configuration leaves. They give the
noise-limited ENOB for a full-swing sine within the usable range: SNR = signal rms / total noise rms,
ENOB = (SNR − 1.76) / 6.02.

| Configuration | Usable swing | Noise (ADC LSB rms) | SNR | ENOB |
|---|---|---|---|---|
| ADC0, old recipe (×0.72 pre-gain), clamp off | ±303 | 0.69 | 49.9 dB | 8.0 |
| ADC0, 0.2 default (gain 1), clamp off | ±303 | 0.63 | 50.6 dB | 8.1 |
| ADC0, calibrated (gain ≈ 1.5), clamp off | ±303 | 0.59 | 51.2 dB | 8.2 |
| ADC2, 0.2 default (gain 0.5), clamp off | ±296 | 0.80 | 48.3 dB | 7.7 |
| ADC2, calibrated (gain ≈ 0.8), clamp off | ±296 | 0.66 | 50.0 dB | 8.0 |
| ADC0, clamp on, calibrated (≈ 780 steps) | 780 p-p | 0.61 | 53.2 dB | 8.5 |
| ADC0, whole ADC range (e.g. with the bias network, doc 13 §7) | 1022 p-p | 0.59 | 55.7 dB | 9.0 |
| Analog noise alone (upper bound) | 1022 p-p | 0.56 | 56.2 dB | 9.0 |

How to read it:

- **The analog noise is the ceiling.** The ADV7842's front end gives ≈ 9 effective bits over the whole ADC range, and
  no setting does better.
- **What limits a clamp-off capture is headroom, not quantisation.** The input rests ≈ 30 % up the range, so a
  symmetric RF signal can only use ±300 steps before it hits the floor. That costs ≈ 0.9 bit. The bias network
  (doc 13 §7) would recover it.
- **The calibrated gain gains ≈ 0.1–0.3 bit.** It removes quantisation noise rather than adding range: on ADC1/ADC2 it
  recovers part of the missing LSB, on ADC0 it fills the code window.
- **`range=wide` gives more headroom in volts (≈ 1.9×), not more bits.** The input-referred noise grows by about the
  same factor (≈ 1.7×), so the ENOB relative to the ADC rails stays about the same.
- **The usual test source is far noisier than the card.** The Focusrite's idle noise (≈ 10.6 codes rms on Y/Pb) is
  far above all of these figures, so measuring the card's own ENOB needs a cleaner source or an open input.
- **These are estimates, not measurements.** A measured SINAD with a clean RF tone is still open (§7).

## 6. What calibration did with this

(The calibration command was removed after 0.2: levels are set by hand, doc 12 §6. This section is kept for the math.)

With nothing playing, `mwadc calibrate` (or the GUI's Calibrate button) measures each active ADC at the default
levels, fits the settling curve and converts the resting output code to its ADC level `x_rest`. It then chooses
(doc 12 §6):

- **Clamp off (any ADC):** the resting level at mid-window, and a gain that makes the smaller of the two distances to
  the ADC rails fill 95 % of half the window:
  - A: G = 0.95 · 511 / h, OFF_A = 512 − G·x_rest
  - B/C: G = 0.95 · 255.5 / h, OFF_BC = 768 − G·x_rest
  - h = min(x_rest + 398, 624 − x_rest)
  - Y resting ≈ 90 codes below z gives G ≈ 1.5–1.66: ≈ 1000 real levels instead of ≈ 600.
- **Clamp on, ADC0:** the trough (= the rest) at code 24, and the distance to the top rail fills the window.

Measured on the card: the predicted and the recorded tone amplitude after calibration agree within 0.3 %.

## 7. Open points

- The ENOB figures in §5b are derived from noise, not measured; a SINAD measurement with a clean RF tone is open.
- The input full scale in volts: ≈ 1.57 V p-p for 1024 codes (`range=normal`), from the sync of a composite source (doc 13 §9); not yet checked with a calibrated source.
- Where exactly the B/C 2·v − 1024 transform happens (doc 09 Q7) is unknown.
- The exact gain cap (≈ 3.9–4) is unconfirmed.
- The anti-alias stop band above 12 MHz is unmeasured; it needs an RF source or a fast edge.
- The clamp-on ADC0 jumps and low-frequency distortion need a closer look before clamp-on is recommended for RF.
- Several undocumented AFE registers were not swept: 0x01, 0x07[4:0], 0x0D–0x11, 0x80–0xE5.
- It is unexplained why the clamp-off CVBS pin rests exactly at z while Y rests ≈ 90 codes lower.
