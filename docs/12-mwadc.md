# 12 — `mwadc`: the capture tool

mwadc (<https://github.com/JonasCz/mwadc>, mirrored into MISRC-GUI as `third_party/mwadc/`) is a Rust workspace that captures raw ADC samples with the stock Magewell driver on Windows, using the
sequence of doc 11 §3. Analog behaviour and the choice of clamp mode are in doc 13. GPL-3.0-or-later.

| Crate | Output | Contents |
|---|---|---|
| `core` (`mwadc-core`) | library | register recipe, clock plans, map alias, `CaptureConfig` (text key/value options), `Device` (open / arm / live front-end changes / restore), threaded `Stream`, calibration and its store |
| `cli` (`mwadc`) | `mwadc.exe` | the command line below; writes session directories |
| `ffi` (`mwadc-ffi`) | `mwadc_ffi.dll` + `ffi/include/mwadc.h` | C API over `core`, used by MISRC-GUI (§7) |

Only the Windows driver path exists (`core/src/win`). Magewell's Linux driver has the same core and private ioctls
(doc 07), so a Linux `Device`/`Stream` could be added behind the same API; nothing is built for it.

## 1. Build and setup

1. Rust with the MSVC toolchain (<https://rustup.rs>; needs the VS "Desktop development with C++" build tools).
2. Magewell Pro Capture driver and the Capture SDK **runtime** (`MWCaptureRT.exe`, in the SDK installer's `Runtime`
   folder), which puts the release `LibMWCapture.dll` in System32. Nothing from the SDK is needed at build time.
3. `scripts\build.cmd` builds `dist\mwadc.exe` and copies the DLL next to it if found (or `cargo build --release`).
   `scripts\build-all.ps1` also mirrors this repository into a MISRC-GUI checkout next to it
   (`third_party/mwadc`) and builds the GUI, whose meson build compiles only `mwadc_ffi.dll` (README, "MISRC-GUI").

On macOS/Linux, `scripts/check.sh` type-checks the Windows build and runs the unit tests; `mwadc export` runs on
any OS.

Supported cards: Pro Capture HDMI (tested), DVI and AIO (untested; doc 15). `mwadc list` shows each card's product
and the hardware revision the driver assumes.

With more than one Magewell card, every hardware command needs `-b N` (the card's rotary-switch number, as `mwadc list`
shows it). No admin rights are needed.

## 2. Commands

```
mwadc list                                   cards and channels
mwadc -b 0 probe                             read-only survey: SDK state, ADV7842 map addresses and key registers,
                                             map dumps, BAR0 basics
mwadc -b 0 status [--watch 0.5]              signal state, CP map address, clamp bit, capture control word
mwadc -b 0 capture [options]                 capture raw samples, then restore the card
mwadc -b 0 calibrate [options]               measure the resting levels with silent inputs, store centres/gains (§6)
mwadc options                                list the -o key=value capture options
mwadc -b 0 reset                             restore the card after an interrupted capture
mwadc export <session> [--kind s16|u16]      one continuous sample file per ADC (any OS)
mwadc -b 0 i2c read|write|dump …             ADV7842 register access (i2c read cp 0xbf 4, i2c write io 0x30 0x88)
mwadc -b 0 bar0 <offset> [count]             read FPGA registers (known-safe offsets only)
```

`capture` options:

| Option | Default | Meaning |
|---|---|---|
| `--rate` | 40M | sample rate; the widest line ≤ 2048 that hits it exactly is chosen (doc 11 §4) |
| `--seconds` / `--frames` | 1 s | capture length |
| `--format` | rgb10 | rgb10: ADC0/1/2, 3 × 10 bit (up to ~100 MSPS); y16: ADC0 only (up to 160 MSPS) |
| `--clamp` | off | ADV7842 analog clamp (doc 13): off = clean on all channels; on = only ADC0 usable, more swing |
| `--adc0/1/2` | comp-y / comp-pr / comp-pb (DVI card: vga-g / vga-r / vga-b) | input per ADC: comp-y, comp-pr, comp-pb, yc-y, yc-c, cvbs, vga-g, vga-r, vga-b, ainN, off. Each ADC reaches only some jacks (doc 13 §2), and each card has only some jacks (doc 15; a pin the card does not wire gets a warning); S-video + composite: `--adc0 yc-y --adc1 cvbs --adc2 yc-c` |
| `--audio` | off | also record the card's line-in (audio.wav, audio.csv) |
| `--audio-clock` | rf | `rf`: audio.wav is locked to the RF sample clock (48000 samples per 40 M RF samples at 40 MSPS, sample 0 = RF sample 0; §9). `card`: the card's own audio clock, as captured |
| `--audio-native` | off | with `--audio-clock rf`, also write the unlocked audio as `audio_native.wav` |
| `--no-raw` | off | stream without writing `frames.raw` (frames.csv and audio still written): long timing runs |
| `--width`, `--lines` | auto, 2048 | override the geometry (2048 lines = largest frame, fewest wake-ups). Smaller frames, e.g. the driver's 720 × 480 default, work too but only add overhead |
| `--set map:reg=val[/mask]` | | extra ADV7842 writes after the recipe (CP writes reach the real CP) |
| `--settle` | 0 | seconds to wait after arming before recording (clamp-off inputs settle with τ ≈ 28 s) |
| `--pool` | 6 | frame buffers between the card and the file writer |
| `-o key=value` | | any capture option (repeatable; `mwadc options` lists them), e.g. `-o aa=on -o aa_bw=16`, `-o range=wide`, `-o gain0=1.5`, `-o centre0=300`, `-o calibration=off` |

Option keys (shared by the CLI, the C API and MISRC-GUI):

| Key | Meaning |
|---|---|
| `rate`, `width`, `lines`, `format`, `adc0`–`adc2`, `clamp` (auto/on/off), `audio` | as the flags above; `clamp=auto` = on when ADC0 is the only active ADC |
| (rate limits) | `rgb10` (1–3 channels): up to 100 MSPS; `y16` (ADC0 only): up to 160 MSPS. Higher is refused (120 MSPS RG10 skips frames on PCIe Gen2 ×1, doc 11 §4). Verified gapless to disk: 100 MSPS RG10 at 386 MB/s, 160 MSPS Y16 at 313 MB/s |
| `aa`, `aa0`–`aa2`, `aa_bw` | anti-alias filters (doc 14 §4): enable all / per ADC, corner in MHz (rounded up to a hardware step: 10, 12, 14, 16, 27, 32, 36, 41, 59 … 145) |
| `range` | analog input range: `normal` (AFE 0x0C = 0x1F) or `wide` (0x00, ≈ 1.9×, more noise; doc 14 §3) |
| `afe_gain` | the same register raw, 0–31 |
| `input_offset` | analog input offset before the ADCs (undocumented AFE 0x11[1:0], doc 14), shared: `+120` (default: idle inputs near mid-scale), `+60`, `0` (the chip default), `-60` ADC codes |
| `centre0`–`centre2` | per ADC, the ADC level (code 0–1023.75, 0.25 steps) placed at output code 512; the gain zooms around it (doc 14 §3a); `auto` = from calibration, else 512 |
| `gain0`–`gain2` | CP gain per ADC, 0–3.996, applied to 12-bit data (doc 14 §2); `auto` = from calibration, else the default (1.0 ADC0, 0.5 ADC1/2) |
| `calibration` | `auto` (apply the stored calibration for this card, inputs, clamp and range) or `off` |
| `set` | an extra register write `map:reg=val[/mask]` |

Ctrl-C stops a capture cleanly; the card is restored either way. If a run is killed hard, the next `capture` notices
the moved maps and resets first, or run `mwadc reset`.

`capture` streams through `core`'s `Stream`. A DMA thread at raised priority waits for each framestore slot and reads
it, by explicit slot index, into a pool of page-aligned buffers that are pinned once. A sink thread hands each frame to
its consumer: the CLI writes it to `frames.raw` straight from the buffer, without a copy. The host CPU never copies or
touches the samples on the way, so a consumer reads each frame once, front to back. If the consumer is slow, the pool
runs dry and the card skips frames; they are counted in `gap_frames` (never lost silently).

## 3. What `capture` writes

Recipe on the real CP (all volatile; undone by the restore and the input re-select):

| Register | Value | Why |
|---|---|---|
| AFE 0x00, 0x01 | power up used ADCs; 0x06 | ADCs on |
| AFE 0x02–0x04 | manual mux, ADC0/1/2 ← chosen pins | routing |
| IO 0x00 / 0x01 | 0x07 / 0x82 | CP in graphics mode on the ADCs |
| AFE 0x12; CP 0xC3 | 0x63; 0x39 (ADI recommended) | 12-bit ADC data; coast |
| CP 0x3E | 0x00 | digital pre-gain bypassed (doc 14 §3) |
| AFE 0x0C[4:0] | 0x1F (`range=normal`) or 0x00 (`wide`) | analog gain (doc 14 §3) |
| IO 0x16/0x17 | PLL_DIV = line width | sample clock |
| CP 0x8F/0x90, 0xAB/0xAC, 0xBF | CH1_FR_LL, line count, force free-run | CP timing from the crystal |
| CP 0x91 bit 6 | 0 (progressive) | the lib sets it when it saw an interlaced signal on Component (doc 11 §3); an interlaced free run never completes a frame |
| IO 0x02 | 0x12 | RGB in, RGB out: CSC pass-through |
| IO 0x05 bit 3 | 0 | real samples during blanking |
| CP 0xBD bit 4 | 1 | DPP bypass |
| AFE 0x05–0x07 | AA filters off (or as set) | full bandwidth |
| CP 0x6C–0x70 | manual digital clamp with 0x6C[4] = 1; CLMP = centre (default 0x800 = ADC code 512), or calibrated (one block) | subtracted before the gain (doc 14 §3a) |
| CP 0x73–0x76 | gain A 1.0, B/C 0.5, or calibrated (one block) | B/C on A's scale (doc 14 §1) |
| CP 0x77–0x7A | offsets A 512, B/C 768 (fixed, one block) | the centre lands on output code 512; at the default levels the output is the raw ADC code |
| IO 0x30 bit 7 | clamp on/off | analog voltage clamp |

Then the map alias, the fake STDI bytes and the custom timing (doc 11 §3). Restore: maps back, our custom timing removed,
IO 0x30 bit 7 set (driver default 0x88), original input re-selected.

## 4. Session output

Each run writes `sessions/<time>_capture/`:

- `log.txt` (console output), `recipe.json`
- `frames.raw`: frames back to back, `capture.json` (format, geometry, stride, sample rate)
- `frames.csv`: per frame slot, device timestamps (100 ns), `gap_frames` (skipped), `torn`, read time, host time
  (`host_us`)
- with `--audio`: `audio.wav` (stereo, 32-bit PCM holding the codec's 24 bits left-justified, 48 kHz; RF-locked
  unless `--audio-clock card`), `audio_native.wav` with `--audio-native` (the card's samples), and `audio.csv` (per
  192-sample block of the card: device timestamp on the same clock as `frames.csv`, host time on the same epoch as
  `frames.csv`, `missed` blocks, and when locked: `locked_position` (locked samples written after this block),
  `locked_frames`, `step_ppm` (clock correction), `error_samples` (locked count minus the RF target))

`mwadc export <session>` writes `adc0.s16`, `adc1.s16`, `adc2.s16` (RG10 bits 10–19, 0–9, 20–29) (signed 16-bit, `(code << 6) − 32768`), the format
vhs-decode reads, and prints the exact rate for `-f`.

## 5. Analysis helpers (`tools/`)

- `tools/raw2wav.py <session>`: real-time WAV (decimated by `--slow`, 40 MSPS → 40 kHz) of the whole capture and a
  full-rate excerpt slowed down by the same factor, each with an Audacity label track (frames, lines, pulses).
- `tools/scope/scope_html.py out.html <dir/name>…`: interactive zoomable viewer (one self-contained HTML page) built
  from `raw2wav.py` output: full-rate window with residual view and markers, plus a whole-run DC strip.

## 6. Calibration

```
mwadc -b 0 calibrate [--seconds 40] [same input options as capture] [--no-save] [--store file]
```

**What it measures.** With nothing playing, it arms the card at the default levels and streams for `--seconds`. For
each frame it records each active ADC's mean, AC rms, minimum and maximum, using every 8th line. It then fits
`y = R + A·exp(−t/τ)` to the means:

- **Long runs** (≥ 42 s, 1.5 × 28 s): τ is searched within 10–60 s.
- **Shorter runs**: τ is fixed at 28 s. Shorter runs cannot separate τ from R; an unconstrained fit of a 20 s run
  wandered to τ = 100 s and a wrong rest.

**What it chooses.** The resting level R gives the ADC level of the rest, and from that the centre and gain (doc 14 §6):

- **Clamp off:** the rest is the centre (mid-window), and the swing to the nearer ADC rail fills 95 % of half the window.
- **Clamp on (ADC0):** the trough goes near code 0, and the swing to the top rail fills the window.

**Where it is stored.** `%APPDATA%\mwadc\calibration.json` (`$MWADC_CALIBRATION` or `--store` overrides it), per card
serial and per ADC, keyed by pin, clamp state and analog range (`afe_gain`), because each of these moves the resting
level. `capture` (and the GUI) apply it automatically when the key matches (`calibration=auto`, the default); explicit
`gainN` / `centreN` win. Stores from before the centre (version 1, CP offsets) are ignored.

**Settling.** With the clamp off, inputs settle with τ ≈ 28 s after every arm, and the CLI restores the card after
each run. A CLI capture right after arming therefore starts off-centre and drifts into place; use `--settle 60`. The
GUI keeps the card armed between captures, so it stays settled.

Measured (board 0, Focusrite idle on Y/Pb; levels from before the centre, as gain and CP offset):

| ADC | Rest (default levels) | ADC level | τ | Gain | Offset |
|---|---|---|---|---|---|
| ADC0 (Y) | ≈ 322 | −77 | 28–32 s | 1.50 | 0x272 |
| ADC2 (Pb) | ≈ 297 | −102 | | 0.81 | 0x353 |

A 1 kHz tone recorded afterwards came out 1.50× and 1.62× larger, as predicted. The "silent" noise on Y/Pb is
≈ 10.6 codes rms: the Focusrite's idle floor, against 0.9 on the open Pr input.

## 7. C API (`mwadc_ffi.dll`) and MISRC-GUI

**C API.** `ffi/include/mwadc.h` documents it. In outline:

- `mwadc_list` → `mwadc_open(board)` → `mwadc_config_set(key, value)` (the keys above) → `mwadc_arm` → `mwadc_start(callback)`
  → `mwadc_stop` → `mwadc_close`.
- The frame callback runs on the sink thread and gets one whole frame (RG10 words, or Y16) plus each ADC field's bit
  position.
- **Re-arming:**
  - With the same clock, geometry and inputs, `mwadc_arm` only changes the front end (clamp, anti-alias, range, gains,
    centres), and this works while streaming.
  - Anything else must wait until the stream is stopped, and it re-locks the card.
- `mwadc_calibrate` runs the calibration above, with a progress callback.
- **Line-in audio** (API 3, flags API 4): `mwadc_audio_start(dev, flags, callback, user, &info)` /
  `mwadc_audio_stop(dev)`. The callback runs on its own thread with blocks of interleaved L/R samples (int32, the
  codec's 24 bits left-justified: `>> 8` gives the sample), the device timestamp (same clock as the frame
  timestamps) and the number of blocks lost before it (found from the timestamps; the SDK's frame number is a ring
  index mod 32). `info` reports the rate (48000), bit depth (24) and source. Audio runs whether or not the card is
  armed or streaming, and through re-arms; `mwadc_close` stops it.
  - `flags = 0`: the card's 192-sample blocks on the card's clock.
  - `flags = MWADC_AUDIO_LOCK_RF`: resampled onto the RF clock of the device's frame stream (§9): `position` = index
    of the first sample since RF sample 0 (RF sample = position × `rf_rate_hz` / 48000), `segment` flags the first
    and last block of a stream, `step_ppm` / `error` show the lock. Blocks only arrive while a stream runs (the last
    2 s are held for one that starts); audio that starts up to 2 s after the stream is padded with silence back to
    RF sample 0; each new stream restarts `position` at 0. A block's sample count varies (≈ 192).
- `ffi/tests/c_smoke.c` exercises all of it on the card, loading the DLL the way the GUI does (audio from before
  arming until after the stream stops, then RF-locked audio over a second stream: it must hold exactly
  RF samples × 48000 / rate samples from position 0).

**MISRC-GUI** (`input/gui_mwadc.c`, Windows): loads `mwadc_ffi.dll` from next to `MISRC.exe` at startup. The GUI
compiles against `ffi/include/mwadc.h` only (no link dependency); the meson build builds the DLL when `cargo` is
found, and the device is simply not listed without the DLL or a card.

- **Data path:** two ADCs feed the GUI's channels A and B in the hsdaoh 12-bit format (10-bit code − 512, × 4), with
  512-line frames (≈ 26 ms).
- **Line-in audio:** with "Line-in audio" on, the card's line-in feeds the GUI's audio path (`BUF_CAPTURE_AUDIO`)
  as CH1 = L, CH2 = R at 48 kHz, so Audio Mon, the meters and the WAV/FLAC audio outputs work as for the other
  sources. It is always locked to the RF clock (§9; no setting): the frame callback moves each frame's audio into
  the ring right after the frame, so the audio ring holds exactly RF samples × 48000 / rate samples, and a
  recording's audio starts and stops at the samples that belong to the RF file's first and last sample (the
  recording is cut at the RF ring position, as for CXADC). Audio Mon hears it up to one frame (≈ 26 ms) later than
  before. CH3/CH4 do not exist here: the quad, 3/4 and CH3/CH4 outputs are greyed "N/A" and
  write nothing while a Magewell card is selected (their saved toggles are kept for other devices), and the
  CH3/4 monitor choice plays CH1/2.
- **Card lifetime:** the card stays armed across stop/start and is restored when another device starts or the GUI
  exits.
- **Toolbar:** the toolbar's MISRC/HSDAOH mode button reads "Mode: Magewell" and is greyed out. That toggle is the
  hsdaoh channel swap and backend choice, which do not apply here.
- **Automation:** every row has a `mwadc_*` settings key (`--config`), and `--mwadc-calibrate <s>` runs the
  calibration.

Settings → **Magewell ADC** (each row shows a one-line description under its name):

| Group | Setting | Values | What it does | Config key |
|---|---|---|---|---|
| Inputs | Channel A | CVBS (ADC0, ADC1), Component Y (ADC0, ADC1, ADC2), Component Pb (ADC2), Component Pr (ADC1, ADC2), S-video Y (ADC0), S-video C (ADC2), by jack then ADC | Jack and ADC for channel A. ADC0 is the 10-bit channel; ADC1/ADC2 carry 9 bits (doc 14 §1). | `mwadc_input_a` |
| | Channel B | as A, on another ADC, or Off | Second channel (3-channel capture: mwadc CLI). Off with A on ADC0 allows rates above 100 MSPS. | `mwadc_input_b` |
| | Sample rate | 20, 28.6, 35.8, 40, 50, 64, 80, 100 MSPS; 120, 140, 160 (one channel) | Two channels: up to 100 MSPS (RG10, PCIe limit, doc 11 §4). One channel on ADC0: up to 160 MSPS (Y16). | `mwadc_rate_hz` |
| Analog front end | Low-pass | Off, 10, 16, 27, 41, 59, 91, 145 MHz | The ADCs' analog low-pass, shared by all ADCs. | `mwadc_aa_mhz` |
| | Input offset | +120, +60, 0, −60 | Analog DC shift before the ADCs (AFE 0x11[1:0]), shared; +120 (default) puts an idle input near mid-scale. | `mwadc_input_offset` |
| Levels | Analog gain | 0–31 | AFE 0x0C, shared: 31 = most sensitive (default), 0 ≈ 1.9× input range with more noise (doc 14 §3). | `mwadc_afe_gain` |
| | Offset (per channel) | −511.75 … +512 ADC codes | Added to the ADC code before the digital gain (sent as `centreN` = 512 − offset): removes a DC offset, or centres the signal before zooming in with the gain. 0 (default) at the minimum gain outputs the raw ADC code. | `mwadc_offset0..2` (quarter codes) |
| | Digital gain (per channel) | 1.0–3.996 (ADC0), 0.5–3.996 (ADC1/2) | CP gain on the 12-bit data: real extra resolution up to ≈ 4×. | `mwadc_gain0..2` (256 = 1.0) |

The clamp is always off and stored calibrations are not used: levels are set by hand and apply live while capturing.

Verified on the card (`--select-device "board N" … --auto-record 3`), all with 0 drops:

- Calibrate 40 s, then record at 40 MSPS on both channels: the test tones landed on the right channels at the
  predicted level.
- 100 MSPS on two channels: 297 M samples per channel in 3 s.
- 160 MSPS on one channel: 475 M samples in 3 s.
- The Video, Spectro and Vector panel views run on the Magewell source.

## 8. Test signal used so far

Focusrite USB audio interface line out into two Component jacks (L → Y, R → Pb), tones from a 48 kHz WAV. It is fine
for kHz tones, but the interface runs at 96 kHz and leaves images at 96 kHz ± f (−45 dBc) plus noise up to ~1 MHz, which
the 20 MHz-wide ADC sees. Filter it (doc 13 §7) or low-pass in analysis when a clean trace matters. Remote-desktop tools
(Parsec) may redirect the default audio device: check that the tone actually arrives.

## 9. Line-in audio and clock drift

The line-in (`--audio`, the C API's audio callback, the GUI's line-in) is stereo, 48 kHz, 24 bit (the SDK reports
source 0x400 "line in", channel-valid mask 0x1; samples are int32 with the low 8 bits always 0). Blocks of 192
samples carry a device timestamp on the same 100 ns clock as the video frames.

Measured on board 0, 2026-11-20: RF (2 channels, 40 MSPS nominal 39.999995) and line-in together for 600 s
(`capture --audio --no-raw --seconds 600 --lines 512`), 0 skipped frames, 0 lost audio blocks; a 320 s run gave the
same numbers within 0.6 ppm. Rates from a linear fit of samples against timestamps:

| Clock | vs device timestamps | vs host (QPC) |
|---|---|---|
| Line-in sample clock | 48000.912 Hz (+19.0 ppm) | 48000.344 Hz (+7.2 ppm) |
| RF sample clock | 39.998149 MHz (−46.2 ppm) | 39.997676 MHz (−58.0 ppm) |
| Device timestamp clock | | host runs +11.8 ppm faster |

- **Not locked.** Audio/RF ratio = nominal + 65.2 ppm, the same against either reference: three independent
  clocks (RF from the ADV7842 crystal, the codec's own, the timestamp counter). Over 600 s the audio gained
  1877 samples (39 ms) on the RF, ≈ 0.23 s per hour. Quarter-run fits wander by ±1 ppm, mostly in the RF clock.
- Audio timestamps step 39999/40000 × 100 ns per block (fit residual ≈ 1 sample rms), so they are good enough to
  resample audio onto the RF timeline (§9.1 does that).
- The line-in had nothing connected in these runs: −90 dBFS rms, peaks ≈ −71 dBFS on both channels (the
  Focusrite feeds Component Y/Pb, not the line-in).

### 9.1 Locking the line-in to the RF clock

`core/src/audiolock.rs` resamples the line-in onto the RF sample clock, so audio and RF files line up for any length:
locked audio sample `n` belongs to RF sample `n × rf_rate / 48000` (rf_rate = the configured rate, 40 M at 40 MSPS),
and sample 0 to RF sample 0. It is on by default in `capture --audio` (`--audio-clock card` turns it off,
`--audio-native` also keeps the card's samples), with `MWADC_AUDIO_LOCK_RF` in the C API, and always in MISRC-GUI.

- **RF clock reference.** The RF stream's DMA thread publishes each frame's start timestamp and RF sample index
  (skipped frames counted) to the device's `RfClock`; a least-squares fit over the last 4 s maps device time to RF
  index.
- **Steering.** The audio side fits its block timestamps (input index ↔ device time, last 4 s). At every block, error
  = locked samples produced up to this block − RF index at its time × 48000 / rf_rate. The read step (card samples per
  locked sample) = the fitted clock ratio × (1 + PI(error)), a 0.1 Hz loop that averages the timestamp jitter. A
  prior on the nominal rates keeps the first fits (a few ms of timestamps) from swinging the ratio.
- **Resampler.** Windowed sinc, 96 taps (Kaiser β 12, cut-off 21.6 kHz, flat to 20 kHz within 0.005 dB), 1024-phase
  table with linear interpolation, read at an explicit fractional position that only ever moves forward by the
  step: no sample is dropped or repeated, ratio changes are ppm pitch changes. Written out rather than taken from a
  crate because alignment and the ±1-sample count need that exact read position.
- **Alignment and gaps.** Output starts at RF sample 0: earlier audio is dropped, and audio that starts up to 2 s
  after the RF stream is padded with silence back to it. Lost audio blocks become silence; skipped RF frames stay on
  the RF timeline. Output waits for the RF frame that covers it, so it ends exactly with the RF stream.
- **Latency:** 1 ms (filter) plus 0–1 frame (≈ 26 ms at 512 lines) for the RF frame to arrive. Without an RF stream
  there is nothing to lock to: no locked audio (the CLI says so; the C API holds 2 s for a stream to start).
- **MISRC-GUI:** the frame callback moves each frame's locked audio into the audio ring right after the frame, and a
  recording is cut at the RF ring position (bounded recording, as for CXADC) with its audio cut at the matching
  sample.
- **Not verified on hardware:** the absolute RF/audio offset. Timestamps are taken as the time of a block's or a
  frame's first sample; checking that needs one signal on the line-in and an RF input at once. Nothing was connected
  to the line-in in these runs (≈ −91 dBFS), so signal quality rests on the synthetic tests.

Unit tests (simulated clocks: audio +19 ppm, RF −46.2 ppm, each with ±2 ppm wander, 1-sample timestamp jitter, lost
audio blocks, skipped RF frames, audio starting before and after the RF): count error within ±0.6 samples over 600 s
(±0.3 after 2 s), start within 0.3 samples, the segment ends with exactly RF × 48000 / 40e6 samples. A 1 kHz tone at
−6 dBFS through the whole loop: SNR 137 dB against the ideal tone at each read position, largest sample error
1.3 LSB (24 bit), so no clicks.

Measured on board 0, 2026-11-20 (`capture --audio --audio-native --no-raw --seconds 600 --lines 512`): 23160 frames,
0 skipped, 0 lost audio blocks.

| | |
|---|---|
| RF samples × 48000 / 40e6 | 28800516 |
| audio.wav (locked) | 28800516 (±0) |
| audio_native.wav (card clock) | 28803840 (+3324: the drift plus the audio started before the RF) |
| count error at the end / max / max after 2 s | 0.00 / 0.13 / 0.03 samples (0.003 after 300 s) |
| step (clock correction) | +65.22 ppm mean (+64.3 … +71.2 after 2 s): the card's audio is read 65 ppm faster |
| audio/RF from whole-run timestamp fits | +65.06 ppm |

MISRC-GUI, `--auto-record 60` at 40 MSPS: RF FLAC 2399006720 samples per channel, × 48000 / 40e6 = 2878808.06; the
stereo CH1/2 WAV has 2878808 samples. 0 drops. `c_smoke.c`: 3 s of locked audio = 144251 samples, exactly the RF
count × 48000 / 40e6, from position 0.
