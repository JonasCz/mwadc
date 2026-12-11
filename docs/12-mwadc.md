# 12 — `mwadc`: the capture tool

mwadc (<https://github.com/JonasCz/mwadc>, mirrored into MISRC-GUI as `third_party/mwadc/`) is a Rust workspace that captures raw ADC samples with the stock Magewell driver on Windows, using the
sequence of doc 11 §3. Analog behaviour is in doc 13 (the analog clamp is always off for capture, doc 14 §5a). GPL-3.0-or-later.

| Crate | Output | Contents |
|---|---|---|
| `core` (`mwadc-core`) | library | register recipe, clock plans, map alias, `CaptureConfig` (text key/value options), `Device` (open / arm / live front-end changes / restore), threaded `Stream` |
| `cli` (`mwadc`) | `mwadc.exe`, `mwadc-utils.exe` | capture to files (§2) and the card utilities (§2.3) |
| `ffi` (`mwadc-ffi`) | `mwadc_ffi.dll` + `ffi/include/mwadc.h` | C API over `core`, used by MISRC-GUI (§7) |

Only the Windows driver path exists (`core/src/win`). Magewell's Linux driver has the same core and private ioctls
(doc 07), so a Linux `Device`/`Stream` could be added behind the same API; nothing is built for it.

## 1. Build and setup

1. Rust with the MSVC toolchain (<https://rustup.rs>; needs the VS "Desktop development with C++" build tools).
2. Magewell Pro Capture driver and the Capture SDK **runtime** (`MWCaptureRT.exe`, in the SDK installer's `Runtime`
   folder), which puts the release `LibMWCapture.dll` in System32. The tools look for it next to themselves, then in
   System32, then on the DLL search path. Nothing from the SDK is needed at build time.
3. `scripts\build.cmd` builds `dist\mwadc.exe` and `dist\mwadc-utils.exe`, the only place the tools are built to
   (earlier build output in `dist\` is removed first). `scripts\build-all.ps1` also mirrors this repository into a
   MISRC-GUI checkout next to it (`third_party/mwadc`) and builds the GUI, whose meson build compiles only
   `mwadc_ffi.dll` (README, "MISRC-GUI").

On macOS/Linux, `scripts/check.sh` type-checks the Windows build and runs the unit tests.

Supported cards: Pro Capture HDMI (tested), DVI, Dual DVI and AIO (untested; doc 15). `mwadc-utils list` shows each
card's device number (its rotary switch), product and the hardware revision the driver assumes. With more than one
card, both tools need `--device N`. A Dual DVI is one device with two channels (own FPGA and ADV7842 each):
`--card-channel 0|1` picks one (refused on other cards). No admin rights are needed, and no environment variables
are read.

## 2. `mwadc`: capture to files

`mwadc` only captures: it sets the card up, records each input to a file of its own (and the line-in to audio files),
and puts the card back when it stops (`--stop-after`, Ctrl-C, or an error). `mwadc --help` is the reference.

| Option | Default | Meaning |
|---|---|---|
| `--device`, `--card-channel` | | the card (§1) |
| `--sample-rate` | 40 | MSPS: 20, 40, 50, 64, 80, 100, 120, 140 or 160 (MISRC-GUI's list without its non-integer 28.636 and 35.795). One input on ADC0: Y16 at every rate (2 bytes per sample: the card is read in about half the frame period, so it recovers from a stall far sooner, doc 11 §4). Otherwise RG10, 1–3 inputs, up to 100 MSPS, or RGB24 with `--bit-depth 8` up to 120 MSPS. Above that only one input, on ADC0. The start-up line gives the share of the card's PCIe link the stream needs (doc 11 §4) |
| `--bit-depth` | 10 | 10, or 8 for two or three inputs (or one not on ADC0): RGB24, 3 bytes per sample instead of 4, the top 8 bits of each 10-bit code (plain truncation, doc 11 §5). Allows 120 MSPS and gives headroom at 80–100 MSPS (RG10 78 % / 97 % of the link, RGB24 58 % / 73 %). Files keep the 10-bit scale (codes in steps of 4). Refused for one input on ADC0: Y16 is read as fast as 8 bits would be |
| `--low-pass` | 0 | anti-alias filter corner in MHz on every ADC: 0 = off, or a hardware step 10 12 14 16 27 32 36 41 59 69 80 91 95 109 126 145 (doc 14 §4). Weak and adds a little noise: an external LPF is recommended instead (doc 16) |
| `--analog-gain` | 31 | AFE 0x0C[4:0], shared: 31 = normal input range, 0 ≈ 1.9× wider (doc 14 §3) |
| `--input-offset` | 120 | AFE 0x11[1:0], shared, in ADC codes: 120, 60, 0, −60 (doc 14) |
| `--stop-after` | | duration captured, as `HH:MM:SS` (MarvinCapture's format; minutes and seconds 0-59), units (`1h30m`, `1h2m3s`, `90m`, `80s`) or bare seconds (`80`), lost frames included; ends with the card frame that reaches it. Without it: until Ctrl-C |
| `--settle` | 0 | seconds between setting the card up and recording (inputs drift with τ ≈ 28 s after a change) |
| `--audio-clock` | rf | `rf`: audio locked to the RF sample clock (§9); `card`: the card's own clock |
| `--overwrite` | | replace existing output files (otherwise refused) |
| `--in1` … `--in3` | | input: `component-y`, `component-pr`, `component-pb`, `svideo-y`, `svideo-c`, `composite` (HDMI, AIO), `vga-r`, `vga-g`, `vga-b` (DVI, Dual DVI, AIO) |
| `--inN-adc` | automatic | `ADC0`–`ADC2` instead of the automatic choice |
| `--inN-offset` | 0 | integer ADC codes, −511…512: the ADC level at the output centre is 512 − offset (as MISRC-GUI's offset) |
| `--inN-digital-gain` | 1 | 0–4 around the centre; 1 = the ADC's own scale on every ADC (ADC0 tops out at 3.996) |
| `--inN-file` | | output file; the extension picks the format (§2.1) |
| `--a1-file`, `--a2-file` | | line-in left / right; the same path for both = one stereo file |

**Routing.** Each input needs an ADC of its own that reaches its pin (doc 13 §2). mwadc tries the assignments in
order and takes the first that works, so `--in1` gets ADC0 when it can (ADC0 has all 10 bits; ADC1/ADC2 deliver 9,
doc 11 §5), then `--in2` the lowest ADC left, and so on; `--inN-adc` fixes one. An impossible set (Component Pb and
S-video C both need ADC2) is refused with what each input reaches. Inputs the card has no jack for, and audio on the
Dual DVI (no line-in), are refused once the card is open.

**Status line** (stderr, redrawn twice a second): captured time (of `--stop-after`), bytes written to all files,
frames lost at the card and at the drive (and audio blocks, if any), and free space and time left on the drive that
fills first (its free space divided by the data rate of the files on it), and the FPGA core temperature (`FPGA 80 C`,
from the SDK's `MWGetTemperature`; about 78–81 °C idle). Below 256 MB free, mwadc stops.

**Losses** are reported as they happen, each saying where it came from:

- `card: N frame(s) lost: the computer did not read the card in time`: the card's framestore overflowed (DMA side,
  system load, PCIe).
- `disk: N frame(s) lost for <file>: the drive did not keep up`: that file's writer queue (about 2 s, at most 1 GiB
  for all files) was full. The sink never waits for a drive, so a slow drive does not cause card losses.
- `audio: N block(s) lost`: the line-in was not read in time.

Lost RF frames are written as the centre code (no signal) once the writer has room, so every file keeps its length
and all inputs and the RF-locked audio stay in step.

Exit codes (MarvinCapture's where they overlap): 0 ok, 1 usage error, 2 device or set-up error, 4 data was lost or
the capture ended abnormally, 130 Ctrl-C (the files are finished first; a second Ctrl-C quits at once).

### 2.1 File formats

RF files hold 10-bit codes 0–1023 with 512 at the centre:

| Extension | Format |
|---|---|
| `.s16` | signed 16-bit LE, `(code << 6) − 32768`: vhs-decode's default |
| `.u16` | unsigned 16-bit LE, `code << 6` |
| `.u8` | unsigned 8-bit, `min((code + 2) >> 2, 255)`: half the size, the two lowest bits rounded away (place the signal with the offset and digital gain first) |
| `.lds` | 10-bit packed as the Domesday Duplicator writes it: 4 samples in 5 bytes, MSB first (`dddconv`'s packing) |

Audio files are 24-bit PCM: `.wav` (with a JUNK chunk that becomes `ds64` when a file passes 4 GiB, i.e. RF64), any
other extension raw little-endian s24 (interleaved L, R for stereo).

### 2.2 Verified

On a Pro Capture HDMI (revision A), to the system SSD: 40 MSPS with three inputs (`.u8`, `.s16`, `.lds`) and stereo
RF-locked WAV (audio length = RF length); 100 MSPS with three `.s16` inputs (600 MB/s); 160 MSPS with one input.
Nothing lost in any of them.

### 2.3 `mwadc-utils`

```
mwadc-utils list                             cards: device number, product, revision, serial, firmware
mwadc-utils --device 0 probe [--out DIR]     read-only survey: SDK state, ADV7842 map addresses and key registers,
                                             map dumps to DIR (default .), BAR0 basics
mwadc-utils --device 0 status [--watch 0.5]  signal state, CP map address, clamp bit, capture control word, FPGA °C
mwadc-utils --device 0 reset                 restore the card after an interrupted capture (input, scan, EDID from
                                             the state file when it applies)
mwadc-utils --device 0 i2c read|write|dump … ADV7842 register access (i2c read cp 0xbf 4, i2c write io 0x30 0x88)
mwadc-utils --device 0 bar0 <offset> [count] read FPGA registers (known-safe offsets only)
```

### 2.4 Capture option keys

The C API and MISRC-GUI set the capture as text keys; `mwadc` sets the same keys from its options:

| Key | Meaning |
|---|---|
| `rate`, `width`, `lines`, `format`, `adc0`–`adc2`, `audio` | sample rate, geometry, `rgb10`/`rgb24`/`y16`, input per ADC (the input names above, `ainN` or `off`), line-in |
| (rate limits) | `rgb10` (1–3 channels): up to 100 MSPS; `rgb24` (1–3 channels, 8 bits): up to 120 MSPS; `y16` (ADC0 only): up to 160 MSPS. Higher is refused (120 MSPS RG10 and 140 MSPS RGB24 skip frames on PCIe Gen2 ×1, doc 11 §4). `mwadc_link_load(format, rate)` (API 8) gives the share of the link a stream needs |
| `aa`, `aa0`–`aa2`, `aa_bw` | anti-alias filters (doc 14 §4): enable all / per ADC, corner in MHz (rounded up to a hardware step) |
| `range`, `afe_gain` | analog gain: `normal`/`wide`, or the register value 0–31 |
| `input_offset` | analog input offset: `+120` (default), `+60`, `0`, `-60` ADC codes |
| `centre0`–`centre2` | per ADC, the ADC level (code 0–1023.75, 0.25 steps) placed at output code 512 (doc 14 §3a) |
| `gain0`–`gain2` | CP gain per ADC, 0–3.996, applied to 12-bit data (doc 14 §2); default 1.0 ADC0, 0.5 ADC1/2 |
| `set` | an extra register write `map:reg=val[/mask]` |

### 2.5 Restore and streaming

Ctrl-C stops a capture cleanly; the card is restored either way, including the 256 bytes of EDID RAM that stand in
for the CP while armed (doc 11 §3). If a run is killed hard, the next capture (or MISRC-GUI arm) notices the moved
maps and restores first, or run `mwadc-utils reset`. Both use the state file `arm` writes before touching the card,
`%APPDATA%\mwadc\state-<serial>-ch<channel>.json`, holding the original input, input scan and EDID; a clean restore
deletes it. It is only a hint: it is used only while the maps are still moved (the hardware decides) and only when it
matches the card's serial and channel, the current boot and the EDID RAM; otherwise it is ignored (and deleted when
the maps are at their defaults), and the current input is re-selected with a warning that the original input/EDID is
unknown. `reset` on a card in normal mode re-selects the current input (clamp on, custom timings removed).

The capture streams through `core`'s `Stream`. A DMA thread at raised priority waits for each framestore slot and
reads it, by explicit slot index, into a pool of page-aligned buffers that are pinned once (about 1.8 s of frames, at
most 512 MB, as MISRC-GUI sizes it). A sink thread splits each frame into its inputs and encodes them, one linear
pass per input, and hands the result to one writer thread per file. If the sink falls behind, the pool runs dry and
the card skips frames; they are counted and reported (never lost silently).

**Start-up.** When the stream starts the card has only just locked to the fake signal and its framestore still holds
the previous capture's frames. The DMA thread reads and drops frames until the framestore has turned over once (8
frames, about 0.4 s at 80 MSPS) with continuous, untorn frames and the reader caught up; only then is frame 0
delivered (RF sample 0, and the start of the RF-locked audio). If that has not happened within 5 s it records anyway
and reports the losses. Skipped frames are measured against the nominal frame period (samples per frame / rate), so
a skip on the first frames is caught too, and `--stop-after` counts them: a lossy capture is as long as a clean one.

**Stalls.** A stall is when the card writes no new frame for the stall timeout: `--stall-timeout`, 3 s by default,
and 3 s in the C API. The stream then stops, and before anything puts the card back it logs its state as warning
lines starting `stall:` (`core/src/win/diag.rs`, docs/09 Q14). `mwadc` prints them to stderr with its other messages;
MISRC-GUI gets them through the log callback (`[MWADC] !` lines).

The dump shows:
- the driver's signal state and the FPGA temperature;
- two looks at the framestore 200 ms apart, to tell whether the card has really stopped;
- the ADV7842 map addresses: back at their defaults means the chip was reset or re-initialised;
- IO 0x42/0x43/0x84, PLL_DIV, and the real CP's free-run bits and STDI;
- every register written at arm that no longer holds its value, the fake STDI bytes included;
- the FPGA capture control word, PCIe link status and sync meter.

Driver notifications other than "frame buffered" (signal or input changes) are shown as they happen too, up to 10.

## 3. What a capture writes to the card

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
| CP 0x6C–0x70 | manual digital clamp with 0x6C[4] = 1; CLMP = centre (default 0x800 = ADC code 512), (one block) | subtracted before the gain (doc 14 §3a) |
| CP 0x73–0x76 | gain A 1.0, B/C 0.5, or as set (one block) | B/C on A's scale (doc 14 §1) |
| CP 0x77–0x7A | offsets A 512, B/C 768 (fixed, one block) | the centre lands on output code 512; at the default levels the output is the raw ADC code |
| IO 0x30 bit 7 | 0 | analog voltage clamp off (on distorts low frequencies, doc 14 §5a) |

Then the map alias, the fake STDI bytes and the custom timing (doc 11 §3). Restore: maps back, our custom timing removed,
IO 0x30 bit 7 set (driver default 0x88), original input re-selected.

## 4. Output

`mwadc` writes only the files it is given (§2.1): no session directory, log, CSV or JSON. Earlier versions wrote
`sessions/<time>_capture/` (`frames.raw`, `frames.csv`, `capture.json`, `audio.wav`, `audio.csv`) and had an `export`
command; the scripts in `tools/` still read that layout.

## 5. Analysis helpers (`tools/`)

- `tools/raw2wav.py <session>`: real-time WAV (decimated by `--slow`, 40 MSPS → 40 kHz) of the whole capture and a
  full-rate excerpt slowed down by the same factor, each with an Audacity label track (frames, lines, pulses).
- `tools/scope/scope_html.py out.html <dir/name>…`: interactive zoomable viewer (one self-contained HTML page) built
  from `raw2wav.py` output: full-rate window with residual view and markers, plus a whole-run DC strip.

## 6. Levels

Levels are set by hand: `--inN-offset` and `--inN-digital-gain` (or the GUI's sliders; keys `centreN`, `gainN`), with the defaults reproducing the raw
ADC code. The calibration command of 0.2 (measure the resting level with silent inputs, store centres and gains per
card) was removed: the GUI never used it, and the levels it chose are easy to set by hand (doc 14 §6 has the math and
the measurements behind it).

**Settling.** With the clamp off, inputs settle with τ ≈ 28 s after every arm, and the CLI restores the card after
each run. A capture right after arming therefore starts off-centre and drifts into place; use `--settle 60` in the
CLI. The GUI arms the card on connect and restores it on disconnect, so wait a minute after connecting before
recording.

## 7. C API (`mwadc_ffi.dll`) and MISRC-GUI

**C API.** `ffi/include/mwadc.h` documents it. In outline:

- `mwadc_list` → `mwadc_open(board, channel)` (channel 1 = a Dual DVI's second; API 6) → `mwadc_config_set(key, value)` (the keys above) → `mwadc_arm` → `mwadc_start(callback)`
  → `mwadc_stop` → `mwadc_close`.
- The frame callback runs on the sink thread and gets one whole frame (RG10 words, RGB24 bytes, or Y16) plus each ADC field's bit
  position.
- **Re-arming:**
  - With the same clock, geometry and inputs, `mwadc_arm` only changes the front end (clamp, anti-alias, range, gains,
    centres), and this works while streaming.
  - Anything else must wait until the stream is stopped, and it re-locks the card.
- **Line-in audio** (API 3, flags API 4): `mwadc_audio_start(dev, flags, callback, user, &info)` /
  `mwadc_audio_stop(dev)`. The callback runs on its own thread with blocks of interleaved L/R samples (int32, the
  codec's 24 bits left-justified: `>> 8` gives the sample), the device timestamp (same clock as the frame
  timestamps) and the number of blocks lost before it (found from the timestamps; the SDK's frame number is a ring
  index mod 32). `info` reports the rate (48000), bit depth (24) and source. Audio runs whether or not the card is
  armed or streaming, and through re-arms; `mwadc_close` stops it. It fails on a card without a line-in (the Dual
  DVI: `mwadc_device_info.line_in` = 0).
  - `flags = 0`: the card's 192-sample blocks on the card's clock.
  - `flags = MWADC_AUDIO_LOCK_RF`: resampled onto the RF clock of the device's frame stream (§9): `position` = index
    of the first sample since RF sample 0 (RF sample = position × `rf_rate_hz` / 48000), `segment` flags the first
    and last block of a stream, `step_ppm` / `error` show the lock. Blocks only arrive while a stream runs (the last
    2 s are held for one that starts); audio that starts up to 2 s after the stream is padded with silence back to
    RF sample 0; each new stream restarts `position` at 0. A block's sample count varies (≈ 192).
- **Temperature** (API 9): `mwadc_temperature(dev, &celsius)`, the FPGA core temperature (0.1 °C steps), any time
  the device is open and from any thread; it does not wait for an arm in progress.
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
- **Card lifetime:** the card is armed on connect and restored to normal video use on disconnect (and when a start
  fails).
- **Toolbar:** the toolbar's MISRC/HSDAOH mode button (the hsdaoh channel swap and backend choice, which do not apply
  here) reads "Magewell settings..." ("Magewell..." / "MW..." on narrow windows) and opens the Magewell settings dialog.
- **Linked capture settings:** with channel B Off, Settings → Capture shows RF B greyed out (N/A) with "Enable this in
  Magewell settings first"; its RF B bits, tag and resample controls are disabled too. Resampling only goes below the
  card's rate: the resample rate cycles through 5, 10, 20, 28.6, 35.8, 40, 50, 80 MSPS, those below the card's rate,
  and an enabled resample rate at or above it (after a rate change) is lowered to the highest one below it (not
  while recording). The rate box shows "from <rate> in Magewell settings". "Magewell settings" is an underlined
  link to the dialog.
- **Status bar:** `FPGA: 80°C` while the card is open (from the first capture until another device is chosen or the
  GUI exits), read once a second; yellow from 90 °C, red from 100 °C (Magewell: up to 100 °C is normal). It is
  the first readout to go when the bar is too narrow.
- **Automation:** every row has a `mwadc_*` settings key (`--config`).
- **Device list:** a card is listed with its Windows name, device number (rotary switch) then product:
  "[Magewell] 00 Pro Capture HDMI", "[Magewell] 01 Pro Capture DVI", …
- **Dual DVI:** each channel is listed as a card of its own ("00-0 Pro Capture Dual DVI", "00-1 …" for the second),
  with its own settings (device serial suffixed `_CH1`). It has no line-in: the audio path stays silent.

**Magewell settings** dialog (toolbar button, or the links in Settings → Capture; each row shows a one-line
description under its name). It opens while capturing and recording: inputs and sample rate are disabled then
(disconnect to change them: they re-lock the card), everything else applies live.

| Group | Setting | Values | What it does | Config key |
|---|---|---|---|---|
| Inputs | Channel A | CVBS (ADC0, ADC1), Component Y (ADC0, ADC1, ADC2), Component Pb (ADC2), Component Pr (ADC1, ADC2), S-video Y (ADC0), S-video C (ADC2), by jack then ADC | Jack and ADC for channel A. ADC0 is the 10-bit channel; ADC1/ADC2 carry 9 bits (doc 14 §1). | `mwadc_input_a` |
| | Channel B | as A, on another ADC and another jack (inputs clashing with A are greyed out), or Off | Second channel (3-channel capture: mwadc CLI). Off with A on ADC0 allows rates above 100 MSPS. | `mwadc_input_b` |
| | Sample rate | 20, 28.6, 35.8, 40, 50, 64, 80, 100 MSPS at 10 bits; 80, 100, 120 MSPS at 8 bits (two channels); 120, 140, 160 (one channel) | Each entry reads `<rate> <bits>`, plus `(<nn>% PCIe b/w)` when it needs 75 % or more of the card's PCIe link for the current inputs (`mwadc_link_load`). Two channels: up to 100 MSPS at 10 bits (RG10), 120 MSPS at 8 bits (RGB24), doc 11 §4; the 8-bit entries are hidden with one channel on ADC0, which is Y16 at every rate, up to 160 MSPS. The help text warns that values close to saturating the link may be less reliable. | `mwadc_rate_hz`, `mwadc_bits` (10/8) |
| Analog front end | Low-pass | Off, 10, 16, 27, 41, 59, 91, 145 MHz | The ADCs' analog low-pass, shared by all ADCs. Weak and adds a little noise: the help text recommends an external LPF instead (doc 16). | `mwadc_aa_mhz` |
| | Input offset | +120, +60, 0, −60 | Analog DC shift before the ADCs (AFE 0x11[1:0]), shared; +120 (default) puts an idle input near mid-scale. | `mwadc_input_offset` |
| Levels | Analog gain | 0–31 | AFE 0x0C, shared: 31 = most sensitive (default), 0 ≈ 1.9× input range with more noise (doc 14 §3). | `mwadc_afe_gain` |
| | Offset (per channel) | −511.75 … +512 ADC codes | Added to the ADC code before the digital gain (sent as `centreN` = 512 − offset): removes a DC offset, or centres the signal before zooming in with the gain. 0 (default) at the minimum gain outputs the raw ADC code. | `mwadc_offset0..2` (quarter codes) |
| | Digital gain (per channel) | 1.0–3.996 (ADC0), 0.5–3.996 (ADC1/2) | CP gain on the 12-bit data: real extra resolution up to ≈ 4×. | `mwadc_gain0..2` (256 = 1.0) |

The clamp is always off; levels are set by hand and apply live while capturing.

Verified on the card (`--select-device "0N Pro Capture" … --auto-record 3`), all with 0 drops:

- Record at 40 MSPS on both channels (with levels from a 40 s calibration, since removed): the test tones landed on
  the right channels at the predicted level.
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
