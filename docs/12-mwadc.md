# 12 — `mwadc`: the capture tool

`mwadc/` is a Rust tool (one binary, `mwadc.exe`) that captures raw ADC samples with the stock Magewell driver on
Windows, using the sequence of doc 11 §3. Analog behaviour and the choice of clamp mode are in doc 13.

## 1. Build and setup

1. Rust with the MSVC toolchain (<https://rustup.rs>; needs the VS "Desktop development with C++" build tools).
2. Magewell Pro Capture driver and the Capture SDK **runtime** (`MWCaptureRT.exe`, in the SDK installer's `Runtime`
   folder), which puts the release `LibMWCapture.dll` in System32. Nothing from the SDK is needed at build time.
3. `mwadc\scripts\build.cmd` builds `dist\mwadc.exe` and copies the DLL next to it if found (or `cargo build --release`).

On macOS/Linux, `mwadc/scripts/check.sh` type-checks the Windows build and runs the unit tests; `mwadc export` runs on
any OS.

With more than one Magewell card, every hardware command needs `-b N` (the card's rotary-switch number, as `mwadc list`
shows it). No admin rights are needed.

## 2. Commands

```
mwadc list                                   cards and channels
mwadc -b 0 probe                             read-only survey: SDK state, ADV7842 map addresses and key registers,
                                             map dumps, BAR0 basics
mwadc -b 0 status [--watch 0.5]              signal state, CP map address, clamp bit, capture control word
mwadc -b 0 capture [options]                 capture raw samples, then restore the card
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
| `--adc0/1/2` | comp-y / comp-pr / comp-pb | input per ADC: comp-y, comp-pr, comp-pb, yc-y, yc-c, cvbs, ainN, off. Each ADC reaches only some jacks (doc 13 §2); S-video + composite: `--adc0 yc-y --adc1 cvbs --adc2 yc-c` |
| `--audio` | off | also record the card's line-in (audio.wav, audio.csv) |
| `--width`, `--lines` | auto, 2048 | override the geometry (2048 lines = largest frame, fewest wake-ups). Smaller frames, e.g. the driver's 720 × 480 default, work too but only add overhead |
| `--set map:reg=val[/mask]` | | extra ADV7842 writes after the recipe (CP writes reach the real CP) |

Ctrl-C stops a capture cleanly; the card is restored either way. If a run is killed hard, the next `capture` notices
the moved maps and resets first, or run `mwadc reset`.

## 3. What `capture` writes

Recipe on the real CP (all volatile; undone by the restore and the input re-select):

| Register | Value | Why |
|---|---|---|
| AFE 0x00, 0x01 | power up used ADCs; 0x06 | ADCs on |
| AFE 0x02–0x04 | manual mux, ADC0/1/2 ← chosen pins | routing |
| IO 0x00 / 0x01 | 0x07 / 0x82 | CP in graphics mode on the ADCs |
| AFE 0x0C, 0x12; CP 0x3E, 0x40, 0xC3 | ADI recommended digitizer values | ADC range, core gain, coast |
| IO 0x16/0x17 | PLL_DIV = line width | sample clock |
| CP 0x8F/0x90, 0xAB/0xAC, 0xBF | CH1_FR_LL, line count, force free-run | CP timing from the crystal |
| IO 0x02 | 0x12 | RGB in, RGB out: CSC pass-through |
| IO 0x05 bit 3 | 0 | real samples during blanking |
| CP 0xBD bit 4 | 1 | DPP bypass |
| AFE 0x05 | AA filters off | full bandwidth |
| CP 0x6C–0x70 | manual digital clamp, 0 | nothing subtracted |
| CP 0x73–0x76 | gain 1.0 | |
| CP 0x77–0x7A | offsets A 0x200, B/C 0x300 (one block) | channels near mid-scale |
| IO 0x30 bit 7 | clamp on/off | analog voltage clamp |

Then the map alias, the fake STDI bytes and the custom timing (doc 11 §3). Restore: maps back, our custom timing removed,
IO 0x30 bit 7 set (driver default 0x88), original input re-selected.

## 4. Session output

Each run writes `sessions/<time>_capture/`:

- `log.txt` (console output), `recipe.json`
- `frames.raw`: frames back to back, `capture.json` (format, geometry, stride, sample rate)
- `frames.csv`: per frame slot, device timestamps (100 ns), `gap_frames` (skipped), `torn`, read time
- with `--audio`: `audio.wav` (stereo, 32-bit, 48 kHz) and `audio.csv` (device timestamp per 192-sample block, same
  clock as `frames.csv`)

`mwadc export <session>` writes `adc0.s16`, `adc1.s16`, `adc2.s16` (RG10 bits 10–19, 0–9, 20–29) (signed 16-bit, `(code << 6) − 32768`), the format
vhs-decode reads, and prints the exact rate for `-f`.

## 5. Analysis helpers (`tools/`)

- `tools/raw2wav.py <session>`: real-time WAV (decimated by `--slow`, 40 MSPS → 40 kHz) of the whole capture and a
  full-rate excerpt slowed down by the same factor, each with an Audacity label track (frames, lines, pulses).
- `tools/scope/scope_html.py out.html <dir/name>…`: interactive zoomable viewer (one self-contained HTML page) built
  from `raw2wav.py` output: full-rate window with residual view and markers, plus a whole-run DC strip.

## 6. Test signal used so far

Focusrite USB audio interface line out into two Component jacks (L → Y, R → Pb), tones from a 48 kHz WAV. It is fine
for kHz tones, but the interface runs at 96 kHz and leaves images at 96 kHz ± f (−45 dBc) plus noise up to ~1 MHz, which
the 20 MHz-wide ADC sees. Filter it (doc 13 §7) or low-pass in analysis when a clean trace matters. Remote-desktop tools
(Parsec) may redirect the default audio device: check that the tone actually arrives.
