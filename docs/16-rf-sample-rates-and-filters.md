# 16 — Sample rates and low-pass filters for tape RF (VHS, S-VHS, DV)

Which sample rate, built-in low-pass setting and external filter to use, so that a tape's RF arrives without aliasing.
Sources, marked in the text:

- **[measured]**: the card's built-in filter, a MiniDV deck's RF and a VHS deck's RF, measured on board 0 on
  2026-12-01 (§2, §3, §3a).
- **[std]**: format figures from the published format standards, not measured here.
- **[wiki]**: the vhs-decode wiki (*Technical Breakdowns*, *Signal Sampling*, read 2026-12-01).
- **[inference]**: reasoning from the above, not tested on a decoder.

## 1. Short answer

| Format | Capture at | Built-in low-pass | External LPF | Store / decode at |
|---|---|---|---|---|
| VHS | 40 MSPS | off with an external LPF; else 27 MHz (16 or 10 also work) | recommended, e.g. the 30 MHz module (§6) | 40, or resample to 20 MSPS (MISRC-GUI Resample A) |
| S-VHS | 40 MSPS | off with an external LPF; else 27 MHz | recommended, as VHS | 40 MSPS (20 MSPS cuts the FM sidebands) |
| DV (MiniDV RF) | 64 or 80 MSPS | off | not needed | keep ≥ 50 MSPS; resampling to 40 MSPS keeps only ≤ 18.3 MHz (§5) |

- The built-in filter is weak near Nyquist (§2), but it does remove VHF spurs far above the band. With the VHS deck
  tested here it cleared aliased spurs that were 7–10 dB above the in-band level (§3a); 27 MHz costs ≤ 1 dB below
  12 MHz. It makes the card's own idle spurs ≈ 15 dB louder (doc 14 §4), which is small next to that.
- What the RF holds far above the band depends on the deck and its cable, so check a new setup once at 160 MSPS
  (§3a).
- Against aliasing near Nyquist, a higher capture rate plus a software resampler beats any analog filter. Use an
  external LPF only when the capture rate must stay low (§6).

## 2. The built-in filter [measured]

The ADV7842 anti-alias filter (AFE 0x05–0x07, doc 14 §4). Its steps are −3 dB corners of a gentle, roughly first- to
second-order roll-off, not cutoffs. Attenuation against filter off, on a MiniDV deck's RF (§3), board 0, ADC0
(the 20–30 MHz rows from an 80 MSPS capture):

| Frequency | 5 MHz | 10 MHz | 15 MHz | 20 MHz | 25 MHz | 30 MHz |
|---|---|---|---|---|---|---|
| 10 MHz setting | −0.7 dB | −2.9 dB | −5.9 dB | −9.2 dB | −12.4 dB | −14.3 dB |
| 27 MHz setting | −0.3 dB | −0.3 dB | −0.9 dB | −1.5 dB | −2.6 dB | −3.5 dB |

- The 10 MHz step falls ≈ 12 dB per octave at most. A good anti-alias filter has ≥ 30 dB where aliases would land
  [wiki: "I like > -30db at Nyquist", on the CX cards' similar weak filter].
- Settings of 41 MHz and above are the same as off below 20 MHz (doc 14 §4).
- The ADC's own noise is added after the filter, so the filter never lowers the noise floor.

## 3. What each format puts on the RF

| | VHS | S-VHS | DV |
|---|---|---|---|
| Luma FM, sync tip → peak white | PAL 3.8 → 4.8 MHz, NTSC 3.4 → 4.4 MHz [std] | 5.4 → 7.0 MHz [std] | — |
| Colour-under | 627 kHz PAL, 629 kHz NTSC [std] | as VHS [std] | — |
| Hi-Fi audio carriers | 1.3 / 1.7 MHz [wiki]; 1.4 / 1.8 MHz on PAL [std] | as VHS | — |
| Channel bit rate | — | — | 41.85 Mbit/s, so its Nyquist is ≈ 20.9 MHz [std] |
| Useful RF up to | ≈ 8–9 MHz [wiki: "an effective 8mhz or 9mhz physical (hardware) low pass filter"] | ≈ 10–12 MHz [inference: FM sidebands above 7 MHz] | > 21 MHz [measured, below] |

MiniDV RF after the deck's equalizer [measured]: board 0, Component Y → ADC0, 80 MSPS, filter off. Level against the
10 MHz level:

| Frequency | 2 MHz | 5 MHz | 10 MHz | 15 MHz | 20 MHz | 25 MHz | 30 MHz | 35 MHz | 39 MHz |
|---|---|---|---|---|---|---|---|---|---|
| Level | −3.0 dB | −0.4 dB | 0 | −2.3 dB | −5.8 dB | −12.4 dB | −21.9 dB | −35.1 dB | −42.3 dB |

DV fills the whole band up to 20 MHz and continues well past it, so 40 MSPS (Nyquist 20 MHz) is too slow for it.

At 160 MSPS (same deck, playing) the RF reaches −45.5 dB at 40 MHz. From 45 to 80 MHz it is flat at −48…−50 dB,
which is the card's idle noise floor (the same level with the deck stopped). So nothing above 40 MHz is left to fold
in at 64 or 80 MSPS [measured].

## 3a. A VHS deck's RF up to 80 MHz [measured]

A PAL VHS deck, playing, on the same input (board 0, Component Y → ADC0), 160 MSPS, filter off. Levels against the
FM carrier peak (≈ 4.5 MHz):

- The noise between the carriers falls from −38 dB at 20 MHz to −56…−58 dB from 40 MHz up.
- On top sit narrow spurs that the DV setup (§3) does not show, so they come with the VHS deck or its cable: −25 dB at
  20.0 MHz, −27 dB at 46.24 MHz, −29…−34 dB at 53–71 MHz, −20.5 dB at 74.68 MHz.

These fold into the band: at 40 MSPS, 74.68 → 5.32 MHz, 46.24 → 6.24 MHz, 71.32 → 8.68 MHz. At 80 MSPS, 74.68 → 5.32
and 71.32 → 8.68 MHz. Narrow peaks at those frequencies, against the median level around each (±0.1 MHz bins):

| Capture | 5.32 MHz | 6.24 MHz | 8.68 MHz |
|---|---|---|---|
| 40 MSPS, filter off | +7…+8 dB | +8…+10 dB | +9 dB |
| 40 MSPS, 10 MHz | +1.1 dB | +0.4 dB | +0.1 dB |
| 40 MSPS, 16 MHz | +0.5 dB | +0.6 dB | 0 dB |
| 40 MSPS, 27 MHz | +1.1 dB | +0.8 dB | +0.9 dB |
| 80 MSPS, filter off | +5.7 dB | +0.2 dB | +5.8 dB |
| 160 MSPS, filter off | +0.9 dB | 0 dB | +0.4 dB |

- Every built-in setting from 27 MHz down clears them at 40 MSPS.
- 80 MSPS without a filter does not: the spurs at 71–75 MHz still fold into the band.
- Where they come from (the deck, or pickup on its cable) is not known yet. Unplugging the cable at the deck end
  would tell.

## 4. Where aliases land

Sampling at fs folds any frequency f to its distance from the nearest multiple of fs, |f − k·fs|. With a wanted band
of 0…B, content between fs − B and fs lands inside the band. So does content within B of any higher multiple
(2fs, 3fs, …), which is how the VHF spurs of §3a reach it. Content elsewhere folds into the empty space above B.

So what matters is the attenuation from fs − B upward, not at fs/2:

| Format, B | fs | Folds into the wanted band | RF level there, filter off |
|---|---|---|---|
| VHS, 9 MHz | 40 MSPS | 31–49, 71–89 MHz, … | noise −47…−58 dB, but VHF spurs at −20…−34 dB fold in [measured, §3a]: use the built-in 27 MHz filter |
| VHS, 9 MHz | 20 MSPS | 11–20 MHz | upper FM sidebands and noise: needs ≥ 30 dB there, so an external LPF |
| S-VHS, 12 MHz | 40 MSPS | 28–52, 68–92 MHz, … | as VHS at 40 MSPS (no S-VHS deck measured) |
| DV, 21 MHz | 40 MSPS | 19–40 MHz, and fs/2 lies inside the band | −5…−42 dB: aliased, not fixable with a filter |
| DV, 21 MHz | 50 MSPS | 29–50 MHz | −20…−42 dB [measured]; the 27 MHz setting adds ≈ 4 dB: marginal |
| DV, 21 MHz | 64 MSPS | 43–64 MHz | at the card's noise floor [measured at 160 MSPS] |
| DV, 21 MHz | 80 MSPS | 59–80 MHz | at the card's noise floor [measured at 160 MSPS] |

## 5. Resampling in software (MISRC-GUI's Resample A)

[read from MISRC-GUI's `output/gui_record.c` on 2026-12-01; not measured]

- It applies when recording: soxr from the card's actual rate down to the chosen rate, High Quality by default
  (`resample_quality_a` = 3).
- That is a long linear-phase filter, flat to ≈ 91 % of the new Nyquist, with a stopband far below anything the ADC
  resolves. It is a proper anti-alias filter, unlike the built-in one.
- For the Magewell, it offers 5, 10, 20 and 40 MSPS. It only runs when the target is below the capture rate.
- The spectrogram shows the live capture before resampling: at 80 MSPS it shows 0–40 MHz.
- Outside MISRC-GUI (`mwadc` CLI files): SoX, or a GNU Radio rational resampler [wiki], do the same.

Per format:

- **VHS:** 40 → 20 MSPS keeps 0–9.1 MHz, enough for VHS [wiki: stores VHS "at 16/18/20 msps" after a software filter].
- **S-VHS:** 20 MSPS would cut at 9.1 MHz, inside the FM sidebands. Keep 40 MSPS.
- **DV:** 80 → 40 MSPS is alias-free, but it keeps only up to ≈ 18.3 MHz, below the 20.9 MHz Nyquist of DV's
  bit rate. Whether a DV RF decoder still works on that is untested [inference]. Keeping 64 or 80 MSPS as captured
  is the safe choice.

## 6. External filters

Use one only to capture at a rate that is low for the band (VHS at 20 MSPS, DV at 50 MSPS). Then:

- Put it between the deck's RF tap or buffer and the card's jack.
- It needs ≥ 30 dB from fs − B upward, with a flat passband to B. Only steep designs manage that: a 5th- to 7th-order
  elliptic or Chebyshev.
  - VHS at 20 MSPS: flat to ≈ 8 MHz and ≥ 30 dB at 12 MHz.
  - DV at 50 MSPS: flat to 21 MHz and ≥ 30 dB at 29 MHz.
- The off-the-shelf parts the wiki names are too gentle for this [wiki]: Mini-Circuits SXLP8+ is "only at -6.61db" at
  10 MHz, and SXLP13+ has 10 MHz in its passband.
- Impedance: Mini-Circuits and most lab filters are 50 Ω; the card's Component inputs are 75 Ω (doc 13). An unmatched
  filter shifts its corner and adds ripple: use a 75 Ω design, or match both sides.
- Any passive filter costs level (doc 13 §7). Use the analog gain (doc 14 §3) to make up for it.
- A cheap "DC–30 MHz" 50 Ω SMA module (vendor sweep: −1.9 dB at 30 MHz, −40 dB at 60 MHz, −80 dB floor from
  ≈ 95 MHz; read off its plot: ≈ −10 dB at 36 MHz, −30 dB at 52 MHz) [inference from the vendor curve, not measured]:
  - Too gentle near Nyquist for DV at 50 MSPS: only −2…−30 dB across the 29–50 MHz that folds into DV's band.
  - Against VHF spurs like the VHS deck's (§3a, 46–75 MHz) it gives ≈ −30…−65 dB, more than the built-in filter.
  - A good guard at 64–80 MSPS: −20…−65 dB over 43–80 MHz. It also removes VHF pickup on the RF cable, such as FM
    broadcast at 88–108 MHz, which at 80 MSPS would fold to 8–28 MHz, right into the band.
  - Passband loss below 21 MHz should be under 1 dB. The group-delay rise near its corner is harmless for VHS; for DV,
    check that the decoder copes.
- A steeper series of the same kind of module, "LPF-xxMK" (vendor figures, not measured; likely 50 Ω):
  - LPF-30MK: −1.3 dB at 30 MHz, −50 dB at 60 MHz, −67 dB at 90 MHz. About 10 dB more than the module above at
    60 MHz. One filter that suits VHS, S-VHS and DV: the 46–75 MHz spurs of §3a drop by roughly 25–60 dB.
  - LPF-10MK: −1.8 dB at 10 MHz, −49 dB at 20 MHz, −65 dB at 30 MHz. Fits VHS only, since it cuts S-VHS sidebands
    and DV. Its −1.8 dB corner sits close to VHS's upper FM sidebands (8–9 MHz), so check its effect on the decode.
- Not suitable: the BG7TBL "10 MHz" filter (sold for GPSDO references) is a band-pass, a 3-pole high-pass in front
  of a 5-pole low-pass. Per reiding.com's sweep it gives −1.4 dB at 10 MHz, −27.6 dB at 20, −44.7 dB at 30 and
  −55 dB at 40. Read off that plot, the low end falls to roughly −5 dB at 5 MHz, −12 dB at 3 MHz, about −30 dB at
  1.4 MHz and below −50 dB under 1 MHz. That removes VHS's colour-under and Hi-Fi carriers and tilts the luma FM.
- For VHS at 40 MSPS, a 10 MHz low-pass (such as LPF-10MK) also clears the 31–49 MHz fold zone. The VHS deck's
  32 MHz spur (§3a) sits there, and a 30 MHz module barely touches it.
- For the Magewell, a higher capture rate plus a software resampler (§5) costs nothing and is better. 64–80 MSPS on one
  or two channels is well within the card's PCIe link (doc 11 §4).
