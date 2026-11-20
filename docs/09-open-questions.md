# 09 — Open questions and the experiments that resolve them

Ordered by how much they can change the plan. Update this file as answers come in.

| # | Question | Why it matters | How to answer | Status |
|---|---|---|---|---|
| Q1 | Does the ADV7842 CP output live ADC samples in forced free-run (`CP_FORCE_FREERUN=1`, `CP_DEF_COL_AUTO=0`)? | The whole "no external sync" design rests on it | PoC via diagnostic I2C ioctl + stock capture (doc 07, doc 11 §7): feed a sine, look for it in frames read by explicit slot index | **answered: yes (2026-11-19)**. With CP_FORCE_FREERUN=1 / DEF_COL_AUTO=0 the CP outputs live ADC samples: 1 kHz and 3.7 kHz test tones captured cleanly (harmonics < −50 dBc) |
| Q2 | Clamp behaviour on a continuous (sync-less) RF signal with manual/frozen clamps; analog coarse clamp drift | DC offset/clipping would corrupt FM demod | same PoC, measure DC level over time and across lines; try `CLMP_FREEZE`, manual values, different AIN/mode combos | **partly answered**: see Q25. Manual digital clamp values (CP 0x6C–0x70) had no visible effect; the analog clamp is what matters |
| Q3 | Which ADV7842 sub-map addresses the Magewell firmware programs (IO 0xF1–0xFE) and the chip's base address (0x20/0x21) | needed for every I2C write | read via ioctl | **answered**: read back on hardware, 11/11 map addresses at ADI defaults |
| Q4 | Which AIN pins the bracket connectors (VGA R/G/B, Y/Pb/Pr, S-video Y/C, CVBS) map to on the HDMI card | selects `ADCx_SW_MAN` values | read AFE 0x02–0x04 while the Magewell driver has each input selected; or continuity to the connector pins | **answered (component)**: driver routes Component → Ain4/5/6 (doc 11 §2–3); mux sweep on hardware: the breakout's green jack is Ain4, blue is Ain5. CVBS/Y-C pins not checked |
| Q5 | Codec model (WM8731 or CL1026), its I2C/SPI control path and MCLK source | audio channels in the custom design | chip marking near audio jack; GSPI/I2C traffic; closed-lib init order | open |
| Q6 | JTAG header / test pads present and reachable without removing the heatsink | pin-map method and brick recovery | board inspection; 4–6 pads near FPGA; check continuity to the FGG484 JTAG balls | open |
| Q7 | FPGA package (FGG484 vs FTG256/CSG325) and DVDDIO level of the ADV7842 P-bus | XDC pin names and I/O standard | marking under heatsink (eventually) or infer from bitstream IOB frames; measure a P-bus pad or the DVDDIO rail | open |
| Q8 | PCIe lane/refclk GTP pins actually used | enumeration of the custom design | candidates from package; volatile JTAG trials | open |
| Q9 | Does the stock FPGA accept arbitrary custom timings from the ADV7842 (for the PoC) or only a mode table? | PoC quality only | try; worst case use a standard VESA mode's pixel clock (e.g. 40 MHz = 800×600@60) | **answered**: the lib matches its own table first (480 lines at 115.8 Hz → 636×477 at y=3); a custom timing applies when stored with `MWSetCustomVideoTimings` (list) and the signal is re-detected. `MWSetCustomVideoTiming` (single) stores nothing and fails with no signal. Windows down to x=0, y=0, cx=cxTotal up to 2048×2048 worked |
| Q10 | Exact DMA controller register base (**answered**: BAR0+0x280 ring, +0x340/+0x380/+0x3C0, doc 11 §16.1) and descriptor flag semantics (only if the "reuse Magewell driver" route is ever revisited) | low | disassembly | parked |
| Q11 | Gain range needed for VCR RF taps vs. ADV7842 input range (1.1 V p-p) and the digital gain registers | external amp needed? | measure tap levels; PoC | open |
| Q12 | Maximum reliable LLC the ADV7842 → FPGA P-bus achieves on this PCB (trace lengths, DDR vs SDR output modes) | top sample rate | try 40/65/100 MHz in PoC via stock FPGA (which already handles 1080p60 at 148.5 MHz 36-bit? Magewell uses `OP_FORMAT_SEL=0x42`, 36-bit 4:4:4 **SDR** (doc 11 §3), so all 36 data pins are routed and run SDR) | **answered for the stock bus**: clean tones captured at 40–100 MSPS on three channels and up to 160 MSPS on one (Y16); no bus errors (0 single-sample outliers) |
| Q13 | Does the FPGA sync meter (video block +0x200) report valid for a force-free-running ADV7842 (HS/VS generated internally)? | Decides whether route A (no external signal) works | Route A of doc 11 §7: enable HD sync meter, force free-run, read `MWGetInputSpecificStatus` / signal state | superseded: route E (fake STDI) needs neither the sync meter nor the VGA patch; not tested |
| Q14 | Does the stock input writer accept x=0, cx=cxTotal, y=0, cy=vtotal (gapless capture with `DATA_BLANK_EN=0`)? What is its x/cx granularity? | Gapless vs. per-line gaps in the sample stream | step cx up to cxTotal and check for dropped/garbled lines with a known tone | **answered: yes (2026-11-19)**, via route E + a stored custom timing (`map-alias lock --full-frame`): window 720×480 at (0,0), PLL_DIV 720 → gapless at 40.035 MSPS (also 636 → 35.36 MSPS). Measured with test tones: in-line sample spacing matches (slope ratio 0.994–0.999) and the frame-to-frame gap is 0 ± 2 samples. Without the custom timing the driver's table mode loses 3 lines per frame (y=3) and, if PLL_DIV ≠ window width, the rest of each line |
| Q15 | Framestore pixel format (4 bytes/pixel: 10:10:10?) and exact packing of `Y16`/`RG10` output | effective bits, unpacking | DC sweep / ramp on ADC0, compare 12-bit ADV7842 code (via CP readback) with captured value | **answered**: RG10 = 2:10:10:10 little-endian word, bits 31:30 always 1, ADC0 → bits 10–19, ADC1 → 20–29, ADC2 → 0–9. Y16 = ADC0, 10 bits MSB-aligned in 16 (low 6 bits 0). Framestore 4 bytes/pixel |
| Q16 | Is the FPGA colour matrix bit-exact identity for YUV→Y16 and RGB→RGB10 at full range and default proc-amp? | raw-ness of stock path | same ramp test; check for missing/duplicated codes | **partly answered**: ADC0 (Y) uses all codes (odd codes ≈ 50 %), consistent with identity; ADC1/ADC2 arrive with 2× scale and the LSB always 0 (9 bits), with gain 0x100 or 0x080 alike. Where the bit is lost is open (Q38) |
| Q17 | Is SYNC2 (component sync source per lib) wired to the Component Y jack on the HDMI card? | route B sync donor jack | feed sync on Y, check CP 0xB1[7] (STDI_DVALID) | open |
| Q18 | Can two ADCs select the same Ain pin (ADC0_SW_MAN = ADC1_SW_MAN), and does `PIXBUS_MSB_TO_LSB_REORDER` reach the FPGA lanes as predicted? | 12-bit trick (doc 11 §13) | ramp test with bus reversal, A gain ×1 / B gain ×0.25 | open |
| Q19 | Windows: exact registry key for `EnableHPSyncMeter` etc.; confirm hidden KS property 0x40000005 (I2C) and 0x40000006 (BAR0?) from user mode | Windows route B (doc 11 §11) | regedit search after install; `IKsControl::KsProperty` read of IO 0x00/0xF1 | **answered (2026-11-19)**: 0x40000005 (I2C) and 0x40000006 (BAR0, product id 0x104 at +0x08) work on driver 1.3.0.4076 (0x1030fec). Registry: `HKLM\SYSTEM\CurrentControlSet\Services\ProCapture\Pro Capture HDMI\Board N, Channel 0` (`EnableHPSyncMeter`=1, `InputSourceScan`=0 …) |
| Q20 | Route D: with HDMI locked and PRIM_MODE switched to graphics (simultaneous mode), does the lib stay LOCKED (CH1_FCL from HDMI-VS, IO 0x74, HDMI 0x07), does the CP PLL lock to HDMI-HS, and does the FPGA capture ADC data? | patch-free, signal-only-on-HDMI raw capture (doc 11 §14.2) | HDMI source in, switch registers, read state + frames with a tone on CVBS | superseded by route E (no HDMI donor needed); not tested |
| Q21 | Can a 192 kHz sound-card pulse train (16 kHz lines, 262 lines) satisfy STDI on Component Y? | sound-card sync donor (doc 11 §14.3) | scope the filtered pulse; read CP 0xB1[7], 0xB8/0xB9 | superseded by route E; not tested |
| Q22 | "Prime and hold" (doc 11 §16.3): after the donor is removed and the lib has stopped input, does re-writing the saved control word at BAR0+0x2020 restart the FPGA writer, and do IRQs and explicit-slot reads keep working? | donor needed only at start-up | Windows hidden property 0x40000006 / Linux resource0; check frame IDs and content | superseded by route E; not tested |
| Q23 | Record-once/replay (doc 11 §16.4): with a never-primed driver (default 720×480 template), do replayed capture-block registers (recorded once with a 720×480 donor) start the FPGA writer and give readable frames, with no donor? | donor-free operation after a one-time recording | dump BAR0+0x2020…0x2078 during a 480p capture; reboot; replay | superseded by route E; not tested |
| Q24 | VFS full-frame slot size reported by the FPGA (BAR0+0x28) — does it hold the intended `w×h×4` across all slots for route A / prime geometries beyond 720×480? | upper bound on donor-free frame size (doc 11 §17.6) | read `xi_device_get_vfs_full_frame_size` / `MWGetVideoBufferInfo` cMaxFrames on the card | **answered**: 256 MB on-board memory, 8 slots; 2048×2048×4 (16.8 MB/slot, 134 MB total) works |
| Q25 | Does the CP analog voltage clamp (automatic, no documented disable) distort a sync-less sine/RF? Does IO 0x30 bit 7 (`VOLTAGE_CLAMP_EN` on the ADV7604; undocumented, default 1 on the ADV7842) switch it off, and is the DC level then stable? (doc 12 §4.2) | Decides whether the stock ADV7842 analog path is usable for RF at all | doc 12 Phase 3 (10 kHz sine: line DC, line-rate spurs), then `mwadc … --voltage-clamp off --frames 600` and watch `frame DC`; `--anvc` as a second option | **answered (2026-11-19)**. Clamp on: per-line DC steps (per-line residual 11 codes rms vs 2.4 with it off); ADC0/Y (Ain4) is clipped flat below its clamp level, Pb (Ain5) clamps near mid-scale and passes a full sine. IO 0x30 bit 7 = 0 switches it off on the ADV7842: clean unclipped sines; the input then floats and drifts ~3–5 codes/s (downwards). `--recenter 1,2` holds the DC within ±5 codes over 5 s but re-centres to the clamp level (A/B/C ≈ 444/361/414 with offsets 0x200/0x300/0x300), so the offsets still need tuning for re-centred use |
| Q26 | Are the hidden KS properties usable from a non-elevated process on a second filter handle opened next to the SDK's? | Windows tooling works as designed | `mwadc probe` (doc 12 Phase 0) | **answered**: yes, from a non-elevated process, on a second handle next to the SDK |
| Q27 | Which RG10 bit field carries ADC0/1/2, and which channel ends up in Y16 when the input colour format is RGB? | channel mapping for export | one signal on one jack at a time, `mwadc analyze` | **answered for ADC0/ADC1**: RG10 word = 2:10:10:10, bits 31:30 always 1; ADC0 → bits 10–19, ADC1 (Ain5, blue) → bits 20–29, ADC2 → bits 0–9 (by elimination; the open Ain6 channel) |
| Q28 | Does the host keep up with ~116 explicit-slot reads/s (720×480 at 40 MSPS); how many framestore slots? | gapless capture without a streaming redesign | `frames.csv` `read_us`/`gap_frames`, `framestore: N slots` in the log | **answered for 720×480**: 8 slots; 116 fps at 720×480 RG10 (160 MB/s) for 600 frames with 0 skipped / 0 torn, ~3 ms per read |
| Q29 | Route E (doc 11 §19): does aliasing the EDID map onto the CP address (IO 0xFD / 0xFA) give plain read/write RAM at 0xB1…0xB9, and does the lib then reach LOCKING with the fake readbacks? | Donor-free, patch-free lock on stock Windows | `mwadc` I2C: move maps, write/read back EDID RAM at 0x44, check `MWGetInputSpecificStatus` / signal state, then start capture | **answered: works (2026-11-19)**. EDID RAM at 0x44 reads back the fake STDI bytes; the driver goes NONE → LOCKING within 0.1 s (reports 636×477, total 636×480, 115.8 Hz), BAR0 0x2020 becomes 0x3 and the writer delivers live frames. The lib rewrites PLL_DIV (IO 0x16/0x17) from its own cxTotal (636, not 720), so the sample rate is 636 × 55.605 kHz = 35.37 MSPS |
| Q30 | Which address is free on the card's I2C bus for the relocated CP map (0x46?) and does any other chip NACK/ACK there? | Route E safety | probe all 8-bit addresses with a read before moving anything | **answered**: this I2C path never NACKs (every address 0x40–0x7E reads 0x00), so free addresses cannot be probed; 0x46 was used with no side effects |
| Q31 | What does the FPGA do when the DS28E01/DNA authentication fails (doc 11 §20)? | Whether a patched stock bitstream is usable | not needed unless the stock bitstream is patched | open |
| Q32 | Where is the ADC top in output codes (floor is 226 at offset A = 0x200)? | Confirms the ≈ 780-step clamp-on swing on Y | offset A ≈ 0x11E, drive Y hotter than the Focusrite can (amplifier/generator), look for the flat top | open |
| Q33 | Does a large or MHz signal move the clamp-off resting level, or interact with Y's bottom clamp (a trough every RF cycle)? | All clamp tests so far used kHz tones | RF or ≥ 1 MHz tone, clamp on and off, compare per-line wander and DC with doc 12 §4.5 | open |
| Q34 | Per-ADC mux codes: `--adc0 comp-pb --adc1 comp-y` did not swap the jacks cleanly (green appeared in bits 0–9, clipped) | Routing two RF signals to chosen ADCs | sweep each ADCx_SW_MAN code with a tone on one jack, map code → pin per ADC | open |
| Q35 | Bias network (doc 12 §4.3 update): CML voltage at the pin, coupling-cap value and location on the Magewell PCB | Full-range clamp-off capture on all channels | measure CML; locate the series caps near the ADV7842; try 100 kΩ to a 0.91 V divider on one input | open |
| Q36 | Crosstalk between Component jacks at MHz (breakout cable, connector, PCB) | Two independent RF channels | tone/RF on one jack, measure on the others | open |
| Q37 | Can ADV7842 HPA_A/B (or INT via `MPU_STIM_INTRQ`) be driven from I2C, and is HPA wired to the HDMI connector's HPD pin? | A software-controlled switch for a bias network | toggle the bits, measure HDMI pin 19 | open |
| Q38 | Where do Pb/Pr lose their LSB and gain their 2× scale: ADV7842 CP output (graphics-mode CSC/offset path) or the FPGA framestore/matrix? | Whether a custom bitstream (doc 08) gets full 12 bits on all three channels | read the P-bus in a custom bitstream, or try other CP output modes (IO 0x02/0x03, `--io02`) and SDK colour formats and watch the odd-code share | open |
| Q39 | Does vhs-decode cope with ≈ 8.8-bit RF (clamp off, ≈ 444 steps)? | Decides whether the bias mod (Q35) is needed | capture real VHS RF on Y and Pb with the clamp off, decode, compare with a reference capture | open |

## Assumptions currently taken as true (verify opportunistically)

- Pro Capture HDMI rev A PCB populates the ADV7842 analog front end identically to the AIO (owner: analog connectors exist).
- Flash is 4 MB (`cbStorage` from `MWGetFirmwareStorageInfo` will confirm; the 1.34 image addresses up to 0x3F2000).
- The card running 1.34 has Factory == Upgrade bitstream (as in the shipped file); the backup will show.
- No other on-board chip must be initialised for the ADV7842 to run (e.g. a clock generator feeding it — the ADV7842 has its own crystal per datasheet; confirm a 28.636 MHz crystal is physically next to it).

## Hardware log 2026-11-19 (Pro Capture HDMI rev A + component breakout, driver 1.3.0.4076, SDK 3.3.1.1456)

Setup: two Pro Capture HDMI cards (board 0 = test card, board 1 idle); Focusrite line out (L 1 kHz, R 3.7 kHz,
0.5 FS) on the breakout's green (Y, Ain4) and blue (Pb, Ain5) jacks; no HDMI donor. Sessions in `mwadc/sessions/`
(not committed).

**Working raw-capture recipe (donor-free, gapless, 3 × 10 bit at 40.035 MSPS):**

```
mwadc -b 0 map-alias lock --force --voltage-clamp off --width 720 --rate 40M --full-frame --frames 600
mwadc -b 0 map-alias reset --clear-timings      (afterwards; then `mwadc -b 0 i2c write io 0x30 0x88`, or `restore <journal>`)
```

- `probe`: IO 0x30 = 0x88, AFE 0x0C/0x12 = 0x1F/0x63, CP 0xC5 = 0x91, core temperature 81 °C.
- Route E locks within 0.1 s (state LOCKING) and the FPGA writer runs (BAR0 0x2020 = 0x3). The driver first matches
  its own table timing for 480 lines at 115.8 Hz: 636×477 at (0,3), cxTotal 636. `--full-frame` then stores a custom
  timing (`MWSetCustomVideoTimings`; the single `MWSetCustomVideoTiming` stores nothing and fails with no signal),
  blanks the fake STDI bytes for a moment, and the driver relocks with 720×480 at (0,0).
- **CP offsets (0x77–0x7A) only latch when all four bytes are written in one transfer.** In graphics mode with CSC
  pass-through the output sits at black = code 0, so an AC signal loses its negative half. A = 0x200 and B = C = 0x300
  (A adds as is; B/C are centred on 0x200) put the channels near mid-scale; now the `mwadc` default (`--offset mid`).
- Manual default colour (CP 0xBF[2] + 0xC0–0xC2), manual clamp values (0x6C–0x70) and IO 0x00/0x01 = component mode
  had no visible effect in this state.
- The ADV7842 PLL register can read back 720 while the effective rate is set by whatever was last applied; measure it
  (in-line slope test) rather than trusting IO 0x16/0x17.
- `i2c-scan`: this I2C path never NACKs (Q30).
- **Frame size and rates (second session).** All gapless (tone phase across frames ±0.5 samples, in-line spacing
  ratio 1.00 ± 0.005), 0 skipped frames unless noted:

  | Window | Format | Rate | MB/s | Frames/s | Notes |
  |---|---|---|---|---|---|
  | 1408×2048 | RG10 (3 ch) | 40.000 MSPS (exact: 88/63) | 160 | 13.9 | best for 40 MSPS work: integer-kHz WAV rates |
  | 2048×2048 | RG10 | 40.005 | 163 | 9.5 | needs `--fake-hz 14` (CH1_FCL 13 bits ≥ 13.7 Hz; the lib only uses the fake duration for matching, the FPGA follows the real syncs) |
  | 2048×2048 | RG10 | 60 / 80 / 100 MSPS | 239 / 316 / 389 | 14.3 / 19 / 23.4 | |
  | 2048×2048 | RG10 | 120 MSPS | ~409 | 24 | **PCIe limit**: 8 skipped, 5 torn of 40 |
  | 2048×2048 | Y16 (ADC0 only, 10 bits MSB-aligned in 16) | 100 / 140 / 160 MSPS | 198 / 279 / 319 | 24 / 33 / 38 | 166 MHz is the driver's custom-timing limit |

  2048 is the widest gapless line (cx = cxTotal, active ≤ 2048) and 2048 lines the most the fake STDI can report
  (11 bits), so 2048×2048 (16.8 MB, 8 slots = 134 MB of the 256 MB) is the largest frame. Y16 carries ADC0 only.
- **Audio:** `--audio` records the card's analog input (`audio.wav`, `audio.csv` with device timestamps) alongside
  the video: source 0x400 line in, 24-bit LPCM 48 kHz, 0 SDK frames missed. Nothing connected, so only the
  noise floor was seen (peak ≈ −77 dBFS); channel order (L0/R0 = samples [i·8], [i·8+4]) not yet checked with a signal.
- **Clamp artefacts** (`captures/2026-11-19/`, README there): the voltage clamp is level-triggered, not a per-line
  window. A channel reaching its clamp level is clipped there and the clamp current glitches the other channels
  (Pb 90–150 codes). Clamp off is clean but drifts −3 … −6 codes/s; 20 ms re-centring pulses hold the DC but each
  causes a DC step of up to ~45 codes.
- **Clamp behaviour per channel (third session; single-tone sweeps, clamp on vs off, IO 0x30 toggled live):**
  - Y / ADC0 (Ain4): bottom ("sync-tip") clamp. The trough is held at ≈ code 470–490 and the DC rides on it
    (DC = trough + amplitude). It adds nothing measurable: >1 MHz residual, <20 kHz residual and per-line wander are the
    same as with the clamp off at every level tested. No drift.
  - Pb / ADC1 (and Pr): mid-level clamp that pushes on the signal continuously: per-line wander and fast glitch bursts
    (median 46 samples, up to 1400) growing with level from the smallest signal (per-line 2.3 codes at ±32, 19 at ±317;
    >1 MHz residual 5 → 17.5 codes). Same with Y silent, so not crosstalk. Not repairable by interpolation.
  - Clamp off: no artefacts on any channel. The level is not floating towards a rail: it relaxes exponentially
    (τ ≈ 25–30 s) to a fixed resting level. Y rests at ≈ 445 on both cards (board 0: Y/Pb/Pr 443/361/414; board 1,
    nothing connected: 448/406/263).
- **ADC range in output codes** (offset A = 0x200, gain 1): Y's ADC floor is code 226 (flat-bottom at 1.0 FS), so
  the window shows ADC codes −226…797; offset A ≈ 0x11E would map the ADC range onto 0…1023. Usable span for
  Y: clamp on ≈ 780 codes p-p (trough ~244 above the floor, ≈ 9.6 bits); clamp off, symmetric around the resting level,
  ≈ ±217 (≈ 8.8 bits).
- **Pb and Pr are 9-bit channels in RG10**: their lowest bit is always 0, and at gain 0x100 they have 2× scale
  (the ADC range spans ~2048 codes, offsets B/C move in 2-code steps). Gain 0x080 restores Y's scale (floor at 226),
  but the LSB stays 0. Y is the only true 10-bit channel.
- **Source "dirt":** the Focusrite plays at 96 kHz; its images at 96 kHz ± f (−45 dBc) and 192 kHz ± f (−61 dBc) plus
  out-of-band noise (20 kHz–1 MHz, ~5 % of amplitude) are what makes the traces fuzzy. Card noise floor: 1.4 codes rms
  (open input), no single-sample outliers in 800 k samples.
- **Re-centring timing** (`mwadc i2c bench`): one I2C write takes 317 µs median, 740 µs p99 (the card's I2C master);
  device time reads in 6 µs. Shortest pulse ≈ 0.32 ms; the clamp switches ≈ 0.3 ms after the logged device time.
- `tools/raw2wav.py` turns a session into real-time (decimated) and slowed full-rate WAVs plus Audacity label tracks.
- Not yet done: MHz-tone continuity check (needs a signal generator; the kHz-tone phase test above already bounds
  inter-frame gaps to ±2 samples), offsets tuned for `--recenter`, VHS RF.
