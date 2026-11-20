# Clamp-mode captures, 2026-11-19

Pro Capture HDMI (board 0), donor-free route E, 1408×2048 frames at 40.000 MSPS (exact: PLL 1408, CH1_FR_LL 1008),
3 channels RG10, offsets `mid`, gapless (checked). Test signal: Focusrite line out, 1 kHz on Component Y (green,
Ain4 → ch1) and 3.7 kHz on Pb (blue, Ain5 → ch2), 0.5 FS, uncalibrated; Pr (Ain6 → ch3) open. The card's analog
audio input was recorded too (nothing connected).

Command for each (plus `--audio`, then `tools/raw2wav.py`):

```
mwadc -b 0 map-alias lock --force --full-frame --width 1408 --lines 2048 --rate 40M <mode>
```

| Name | `<mode>` | Frames |
|---|---|---|
| `clamp_on` | `--voltage-clamp keep` (IO 0x30 = 0x88) | 30 (2.2 s) |
| `clamp_off_drift` | `--voltage-clamp off` | 140 (10 s) |
| `recenter_2s_2ms` | `--voltage-clamp off --recenter 2,2` | 140 |
| `recenter_1s_20ms` | `--voltage-clamp off --recenter 1,20` | 140 |

## Files (per name)

- `*_rt.wav`: whole capture in real time, mean of 1000 samples, 40 000 Hz, 3 channels (ch1 Y, ch2 Pb, ch3 Pr).
- `*_full.wav`: every sample of a 20 ms excerpt (40 ms for `recenter_1s_20ms`), header 40 000 Hz = slowed ×1000,
  so 1 s in the file = 1 ms of signal. Re-centring runs start 5 ms before the first pulse.
- `*_rt_labels.txt`, `*_full_labels.txt`: Audacity label tracks (File → Import → Labels): mode, finding, frame starts,
  re-centring pulses (logged device time; the actual clamp switch lags by one I2C write), every line start (full),
  and detected glitches (> 90 codes on Pb, full).
- `*_card_audio_in.wav` (+ `_labels.txt`): the card's line-in, 48 kHz, 32-bit; labels mark video frame starts on the
  same device clock.
- `overview.png`, `artefacts.png`, `mode_stats.json`.

Samples are written as `(code − 512) × 64`, so full scale of the WAV is the ADC's 10-bit range.

## What the artefacts are

| Mode | What you see / hear | Numbers |
|---|---|---|
| clamp on | Y has a bottom clamp: its trough is held at ≈ code 480 and it is otherwise clean. Pb has a mid-level clamp that keeps pushing on the signal: per-line wander plus glitch bursts, growing with level (later single-channel tests: Pb alone shows them too, so not crosstalk from Y). | Pb per-line wander 17–19 codes rms at ±317 |
| clamp off | Clean: no glitches, no line steps, no clipping. DC relaxes slowly to a fixed resting level (τ ≈ 25–30 s, measured later over 7 min), not towards a rail | initially −5.6 / −4.0 / −2.7 codes/s (Y/Pb/Pr) |
| 2 ms pulse / 2 s | Each pulse nudges DC by a few codes (−6 … +24), glitches only inside the pulse. Too short to restore; the drift continues | −4.8 / −3.5 / −2.6 codes/s between pulses |
| 20 ms pulse / 1 s | DC held (sawtooth around a level), but each pulse jumps DC by up to ~45 codes, sign depending on signal phase, and the pulse itself has the clamp-on glitches | ≈ ±0.4 codes/s between pulses |

The per-line residual of the 3.7 kHz sine is at the noise floor (≈ 1.2 codes rms) with the clamp off. The ~15-code
residual of the sine fit in every mode is the source, not the ADC: the Focusrite runs at 96 kHz and leaves images at 96 kHz ± f (−45 dBc) plus
out-of-band noise up to ~1 MHz. Harmonics are below −50 dBc; the card's own floor is 1.4 codes rms.

For RF this means: clamp off is clean, and the drift (a few codes/s, ≈ 0.5 % of full scale per second) is slow enough
to remove in software or with rare re-centring. If re-centring is used, do it during a known gap (VBI) with ≥ 20 ms,
or accept a DC step per pulse. With the clamp on, a signal that never reaches a channel's clamp level is not
disturbed; an RF signal centred mid-scale on Pb/Pr probably never does, which is worth a test with real RF.
