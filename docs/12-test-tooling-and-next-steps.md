# 12 — Test tooling (`mwadc`) and next steps

Goal of this stage: find out on real hardware, with the **stock signed Windows driver and stock
firmware**, whether raw ADC samples can be pulled out of the Pro Capture HDMI, in two modes:

1. **HDMI as lock donor** (route D, doc 11 §14.2): any HDMI source keeps the driver locked while the
   ADV7842's processing path is switched to the ADCs. Any HDMI resolution should do; the tool takes the
   geometry from whatever locks.
2. **No sync donor**, at a reduced/fixed geometry: free-running ADV7842 plus a restarted FPGA input
   writer (prime-and-hold, doc 11 §16.3, and record/replay at the driver's default 720×480 template,
   §16.4).

Nothing here flashes the card. All writes go to ADV7842 registers (volatile, reset by re-selecting the
input or reloading the driver) or to the FPGA capture-block registers (volatile, card-local DDR only).

Status: **run on hardware 2026-11-19**: route E (Phase 4b) gives gapless donor-free capture at 40 MSPS; results and the
working command line are in doc 09, "Hardware log 2026-11-19".

## 0. Next session with the card: checklist

Do these in order; each step's details are in §3. Add `-b <rotary switch>` to every command when more
than one Magewell card is installed (§2). Keep every `sessions/` folder: the logs are the results.

1. **Build and find the card** (§1): `mwadc\scripts\build.cmd`, then `mwadc list`. Note which board number
   is the Pro Capture HDMI.
2. **Read-only bring-up** (Phase 0): `mwadc -b N probe`. Check that the hidden I2C/BAR0 properties work,
   the map addresses match, and IO 0x30 reads 0x88. With an HDMI source locked, save
   `bar0 save hdmi_locked.json`; with a 720×480 HDMI mode, `bar0 save template_720x480.json`.
3. **Register persistence** (Phase 1): `raw --dry-run`, then `raw`, `status --watch 0.5`, `restore`.
4. **HDMI donor, nothing on the analog inputs** (Phase 2): lock stays LOCKED after the switch? Frames
   are live ADC noise, not the HDMI picture?
5. **10 kHz sine on Component Y** (Phase 3), as four runs: clamp on (baseline), `--voltage-clamp off`,
   `--voltage-clamp off --current-clamp off`, and `--gain keep` vs `--gain unity`. Read `line DC`,
   line-rate harmonics and `frame DC` (drift) in each `analyze` output. If it drifts with the clamp off,
   add a long run with `--recenter 2,2` and note the drift rate (§4.4). In the AFE 0x01 bit tests,
   check each channel separately: a per-channel clamp bit would enable the §4.4 flip-flop.
6. **0.5–2 MHz tone** (Phase 3, last part): `analyze --tone 1M` to check that lines and frames are
   contiguous.
7. **One signal on one jack at a time** (Q27): which RG10 field is ADC0/1/2.
8. **Donor-free** (Phase 4): `prime-hold`, then after a reboot `donor-free --template
   template_720x480.json`.
9. **VHS RF** (Phase 5), only once steps 5–6 look clean: capture, `analyze --export s16`, vhs-decode.
10. **Write the answers into doc 09** (Q3, Q14–Q16, Q19–Q28).

If step 2 fails (hidden properties missing or denied), stop and see §6.

## 1. What was built

`mwadc/` is a Rust crate (one binary, `mwadc.exe`). Rust was chosen because the SDK is a plain C DLL
(easy FFI) and the result may later be folded into existing Rust code.

| Module | Role | OS |
|---|---|---|
| `win/sdk.rs` | `LibMWCapture.dll` loaded at run time (libloading), packed structs mirroring `MWCaptureExtension.h` (pack 1; sizes asserted at compile time) | Windows |
| `win/ks.rs` | Hidden KS properties of `MWProCapture.sys`: `0x40000005` ADV7842 I2C, `0x40000006` BAR0, via `DeviceIoControl(IOCTL_KS_PROPERTY)` on the channel's device path, the same mechanism the SDK DLL uses | Windows |
| `win/capture.rs` | Capture by **explicit framestore slot** (no placeholder images, doc 11 §5), every slot in order, with skipped-frame and torn-frame detection from device timestamps; writer thread | Windows |
| `win/cmd.rs` | The commands/experiments below | Windows |
| `win/registry.rs` | List/set driver registry values (`InputSourceScan`, `EnableHPSyncMeter`, …) | Windows |
| `adv7842.rs` | Map addresses, register recipe for raw mode (doc 11 §7), packing of clamp/gain/PLL/free-run fields | any |
| `bus.rs` | Register-access trait, **journal** of every write (old value kept), verify ("did the driver overwrite it?"), restore; BAR0 safety ranges | any |
| `timing.rs` | Free-run sample-clock planner (`F = PLL_DIV × 28.63636 MHz / CH1_FR_LL`) | any |
| `analyze.rs` | Offline analysis of a capture (bit activity, stats, line DC, spectrum, phase-based gap detection, s16/u16 export) | any |

Every hardware run creates `sessions/<UTC time>_<command>/` with `log.txt` (the full console output),
register dumps (`before/`, `after/`), `recipe.json`, `journal.json` (for `mwadc restore`),
`frames.raw`, `frames.csv` (per frame: slot, device timestamps, skipped frames, torn flag, read
time) and `capture.json` (geometry, format, nominal sample rate).

### Build (Windows)

1. Install Rust with the MSVC toolchain (<https://rustup.rs>; needs the VS "Desktop development with
   C++" build tools).
2. Install the Magewell driver (`MWProCapture_Win10_4323`) and the Capture SDK **runtime**
   (`MWCaptureRT.exe`, inside the SDK installer's `Runtime` folder): it puts the release
   `LibMWCapture.dll` in System32. (The SDK installer itself only installs the debug
   `LibMWCaptured.dll`, which `mwadc` falls back to.)
3. `mwadc\scripts\build.cmd` (or `build.ps1 -SdkDll <path>`) builds `dist\mwadc.exe` and copies the DLL
   next to it if found. Nothing from the SDK is needed at build time.

On macOS/Linux, `scripts/check.sh` type-checks the Windows build (`rustup target add
x86_64-pc-windows-msvc`) and runs the unit tests. `mwadc plan` and `mwadc analyze` run on any OS, so
captures can be analysed on the Mac.

### Safety model

- `--dry-run` logs every register write (old → new) without writing.
- Every write is journaled; `mwadc restore sessions/…/journal.json --reselect hdmi` undoes it and makes
  the driver re-initialise the ADV7842.
- BAR0 reads are limited to offsets the driver itself reads (product id, link, memory size, ref clock,
  sync meter, capture block 0x2020–0x21FF); BAR0 writes to the capture input writer 0x2020–0x207B.
  The DMA blocks (0x280–0x3FF) are unreachable without `--unsafe-bar0`. The driver does **no bounds
  check** on the BAR0 property, so a wrong offset could crash Windows.
- Never use the ID/auth EEPROM properties (`0x40000001/2/4/8`); `mwadc` does not.

## 2. Command overview

**Selecting a card.** With more than one Magewell card installed, every hardware command needs
`--board N` (`-b N`), where N is the card's rotary-switch number (0–F), the same number the Magewell
driver and tools show. `--channel` picks the channel on that card (default 0; the Pro Capture HDMI has
one). `--device I` selects by SDK enumeration index instead. With a single card no option is needed;
with several and none given, `mwadc` refuses and lists them. Every session log records the selected
board and serial number.

```
mwadc list                    [0] board 0 (rotary switch) channel 0: ... / [1] board 1 ...
mwadc -b 1 probe
mwadc -b 1 hdmi-donor --rate 40M
```

| Command | What it does |
|---|---|
| `list` | SDK version, channels with board (rotary switch) and channel number, device paths |
| `probe` | Read-only survey: SDK state, I2C sanity check (IO 0xF1–0xFE map table), key ADV7842 registers, full map dumps, BAR0 survey, driver registry |
| `status [--watch 0.5]` | Signal state plus lock-related registers (STDI DVALID, FCL, TMDS, CP free-run, capture control word, sync meter) |
| `input <hdmi\|component\|cvbs\|yc> [--scan off]` | Select input via SDK |
| `i2c read/write/dump` | Raw ADV7842 access (`i2c read cp 0xbf`, `i2c write cp 0xbf 0x01`) |
| `i2c-scan [--range 0x40,0x7E]` | Read-only: which 8-bit I2C addresses answer (Q30, picks `--cp-new` for the map alias) |
| `map-alias test\|lock\|reset` | Route E (doc 11 §19): move the CP map, put the EDID RAM on 0x44, fake the lock (Q29) |
| `bar0 read/write/save/load` | Capture-block access; `save` writes a JSON "template" usable by `donor-free` |
| `plan --width W --lines H 40M 64M …` | Free-run clock settings and their exact rates |
| `raw [--clock freerun:720,480,40M]` | Apply only the raw recipe |
| `hdmi-donor` | Route D experiment end to end |
| `prime-hold` | Lock with a donor, remove it, restart the writer, capture |
| `donor-free --template F \| --synthesize` | No donor at all |
| `capture` | Capture with whatever is configured now (optionally holding the control word) |
| `restore <journal.json>` | Undo |
| `analyze <session> [--tone 1M] [--export s16]` | Offline analysis/export |
| `registry list/set` | Driver registry values (admin for `set`) |
| `i2c bench [N]` | Time N I2C writes (IO 0x30, value unchanged) and device-time reads |
| `map-alias reset --clear-timings` | Also empty the driver's stored custom-timing list |

Added after the first hardware session: `--offset mid\|keep\|A,B,C` (CP output offsets, written as one block),
`--full-frame` (store a custom timing so the window covers every sample; `map-alias lock`), `--fake-hz` (fake frame
rate for frames longer than 73 ms), `--audio` (record the card's line-in next to any capture).

Raw-recipe options shared by the experiments (defaults in brackets): `--adc0/1/2` [comp-y, comp-pb,
comp-pr], `--clamp` [manual0 = digital fine clamp subtracts nothing], `--gain` [unity 0x100], `--aa`
[off], `--io02` [0x12 = RGB full in → RGB out, CSC pass-through], `--keep-blanking`, `--no-dpp-bypass`,
`--no-graphics`, `--voltage-clamp on|off|keep` / `--current-clamp on|off|keep` [keep] (IO 0x30 bits 7/3,
§4.2), `--anvc START,DURATION` (§4.1), `--set map:reg=val[/mask]` (repeatable; with `/mask` only those
bits change), `--reapply` (re-write when the driver overwrites), `--recenter EVERY_S,HOLD_MS`
(periodic clamp pulse, §4.4).

Capture options: `--frames` [32], `--format` [rgb10; also y16, rgb24, bgra, grey], `--color`/`--quant`
[auto/full: SDK input colour format = output format, so the FPGA matrix should be identity], `--size`,
`--newest-only`, `--tone`.

## 3. Test plan

### Phase 0 — bring-up, read-only (do this first)

```
mwadc list
mwadc probe
mwadc status
```

Check in `log.txt`:

| Look for | Answers |
|---|---|
| product `0x104`, inputs offered HDMI/Component/CVBS/Y-C (no VGA) | doc 11 §2 on this unit |
| `I2C channel 0: IO map addresses … [11/11 match ADI defaults]` | hidden I2C property works from user mode (Q19), map addresses (Q3) |
| a Win32 error 1168/1170 on the KS calls | the hidden properties don't exist in this driver build → stop, see §6 |
| access denied (5) | retry from an elevated prompt |
| `0x0008 = 0x00000104` in the BAR0 survey | BAR0 property works and really is BAR0 (Q19) |
| `0x0028` memory size, framestore slot count | slot size / frame limits (Q24) |
| `0x2020` control word and windows with HDMI locked vs. not | baseline for prime/replay (Q22/Q23) |
| registry dump | exact key for `InputSourceScan`, `EnableHPSyncMeter` (Q19) |
| `io 0x30 = 0x88` | both clamp-enable bits set, as on the ADV7604 (§4.2). Any other value: note it before step 5 |
| `cp 0xc5 = 0x91`, `cp 0xc6..0xca` | clamp-window registers at reset/driver values (§4.1) |
| `afe 0x01`, `afe 0x0c`, `afe 0x12` | analog power-down bits and ADI "ADC range" values the driver left |

Also save a baseline with an HDMI source locked: `mwadc bar0 save hdmi_locked.json`, and the same with
a 720×480 (480p) HDMI mode: `mwadc bar0 save template_720x480.json`. That second file is the
"record once" for the donor-free mode (Q23); keep it.

### Phase 1 — register persistence without capture

```
mwadc --dry-run raw --clock freerun:720,480,40M
mwadc raw --clock freerun:720,480,40M
mwadc status --watch 0.5        (watch for ~30 s, then Ctrl-C)
mwadc restore sessions/<…_raw>/journal.json --reselect hdmi
```

`raw` prints which registers the driver overwrote. Expectation from doc 11 §3: nothing, as long as the
input and the signal don't change. `CP FF` bit 4 should show free-run.

### Phase 2 — HDMI donor (route D), any resolution

Plug any HDMI source in (a second GPU output works; prefer a progressive mode, RGB 4:4:4 full range).
Leave the analog inputs open or terminated first.

```
mwadc hdmi-donor --clock line-locked --frames 32
mwadc hdmi-donor --clock freerun-gapless --rate 40M --frames 64
mwadc hdmi-donor --clock freerun-gapless --rate 40M --format y16 --frames 64
```

- The recipe also applies ADI's recommended digitizer settings (AFE 0x0C = 0x1F, AFE 0x12 = 0x63,
  CP 0x3E/0x40/0xC3), which HDMI mode leaves at different values (§4.1).
- `observe` prints the lock state for 3 s after the switch to the ADCs. **State staying LOCKED with
  `FCL` non-zero is the key result for Q20.**
- With nothing connected, the analysis should show ADC noise around mid-scale: frames distinct, low
  bits toggling ~50 %, no HDMI picture content. An unchanged HDMI picture means the switch to the ADCs
  did not take effect; identical frames mean a stalled writer or a status image.
- `line-locked`: LLC = donor pixel clock, each line loses (htotal − width) samples (expected gaps).
  `freerun-gapless`: CP line = capture width, window moved to x=0, y=0; intended to be gapless (Q14).
- Resolution: anything up to 2048 wide works in principle. Wider donors give lower line rates for the
  same sample rate, which keeps the CP PLL in range at high rates.

### Phase 3 — 10 kHz sine (your first analog test)

Feed a line-level sine into **Component Y** (Ain4, routed to ADC0 by default; Pb/Pr are ADC1/ADC2).

```
mwadc hdmi-donor --clock freerun-gapless --rate 40M --frames 64
mwadc analyze sessions/<…_hdmi-donor> --field 0
```

What this shows:
- **Response at low frequency and the analog clamp.** The CP path's analog voltage clamp (§4.1)
  re-levels the AC-coupled input once per CP line. A 10 kHz sine (5.5 lines per period at 55 kHz
  lines) shows whether it does: look at `line DC` (line-mean jumps), the **line-rate harmonics in
  dBc**, and the min/max envelope. A clean result is a pure 10 kHz peak with line-rate spurs far down
  (< −60 dBc) and no per-line steps.
- **Scaling/linearity.** `distinct codes`, `low N bits always 0` and the bit-activity table show how the
  10 bits sit in the RG10 word and whether the FPGA matrix is identity (no missing/duplicated codes;
  Q15/Q16). Sweep the level until it clips to find full scale (expected ≈ 1.6 V p-p at the jack,
  §4).
- 10 kHz is too slow for the per-line **phase continuity** check (it needs ≥ 4 cycles per line). For
  Q14, add one run with a **0.5–2 MHz** tone: any signal generator, or a square wave from a Raspberry
  Pi GPCLK / microcontroller timer through an attenuator (the fundamental dominates). `analyze --tone 1M`
  then reports the samples missing at each line and frame boundary: ≈0 everywhere means a contiguous
  stream.

Then the clamp runs (§4.2). Do them even if the baseline looks clean, because they also tell whether
the input holds its DC level without the clamp:

```
mwadc hdmi-donor --clock freerun-gapless --rate 40M --frames 600 --voltage-clamp off
mwadc hdmi-donor --clock freerun-gapless --rate 40M --frames 600 --voltage-clamp off --current-clamp off
mwadc hdmi-donor --clock freerun-gapless --rate 40M --frames 64 --gain keep
mwadc hdmi-donor --clock freerun-gapless --rate 40M --anvc 8191,1
```

If `frame DC` drifts with the clamp off, repeat with periodic re-centring (§4.4), e.g.
`--voltage-clamp off --recenter 2,2 --frames 1200`.

Compare `line DC`, the line-rate harmonics and `frame DC` (first/last/min/max frame mean: a steady trend
means nothing holds the DC level any more; §4.2 explains what each outcome means and §4.3 the
hardware fix). `--gain keep` leaves the driver's 0x320 (×3.125), which ADI recommends for full-range
output; compare min/max codes at clipping with the unity default (§4.1 "Gain").

Only if `--voltage-clamp off` does nothing: probe the analog power-down bits in AFE 0x01 one at a time.
The recipe writes 0x06; candidates for the clamp are bits 3 and 5 (§4.2):

```
mwadc hdmi-donor --clock freerun-gapless --rate 40M --set afe:0x01=0x08/0x08
mwadc hdmi-donor --clock freerun-gapless --rate 40M --set afe:0x01=0x20/0x20
```

A bit that kills the signal entirely is the input mux or output buffer; one that removes only the
per-line steps is the clamp. Feed the sine to all three component jacks (a splitter is fine here) and
compare the three fields: a bit that affects only one channel is a per-channel clamp control, which
would make the dual-input flip-flop of §4.4 possible. All of these writes are volatile (`restore`, or re-select the input).

### Phase 4 — donor-free

```
mwadc prime-hold --rate 40M --frames 64               (HDMI donor connected at start, unplug when asked)
mwadc donor-free --template template_720x480.json --rate 40M --frames 64   (after a reboot, no donor)
mwadc donor-free --synthesize --rate 40M --frames 16  (long shot, no recording at all)
```

- `prime-hold` saves `prime.json` (usable as a template), applies the recipe with a free-run clock
  whose line equals the primed width, waits for you to remove the donor, rewrites the control word
  that the driver's `StopInput` zeroed, and keeps a watchdog on it. Watch for `no new frame` (writer
  not running, Q22), torn/skipped frames, and the driver overwriting registers.
- `donor-free --template` needs a 720×480 recording on a never-primed driver (doc 11 §16.4, Q23); a
  template of any other size is only valid if the driver was primed at that size since it loaded.
- `--synthesize` reuses whatever the capture block holds and just sets the enable bit and a 720×480
  window; the control word format is unknown, so expect it to fail. It is cheap to try.

### Phase 4b — route E: fake the lock by aliasing I2C maps (doc 11 §19, Q29/Q30)

No donor and no driver patch. Component is selected, the raw recipe goes onto the real CP, the CP map is
moved to another I2C address (IO 0xFD) and the EDID map, which is 256 bytes of RAM, is put on 0x44
(IO 0xFA). The six CP registers the lib reads for its Component lock check (0xB1 0xB3 0xB4 0xB5 0xB8
0xB9) then come from EDID RAM, where `mwadc` has written a stable "525-line (or `--lines`) progressive
HS/VS signal" at the frame rate of the free-run plan.

```
mwadc i2c-scan                                  (read-only; which addresses are silent, i.e. usable for --cp-new)
mwadc map-alias test [--cp-new 0x46] [--full]   (moves both maps, tests the EDID RAM, puts everything back)
mwadc map-alias lock --rate 40M --width 720 --lines 480 --frames 64
mwadc map-alias reset                           (if anything was left moved; only touches IO 0xFA / 0xFD)
```

- `i2c-scan` sends, per address, a start, the write address, sub-address 0, a restart and a read. If every
  unknown address answers (this I2C path does not report NACKs) it says so, because silence is then no
  evidence that an address is free; `map-alias test` still tells you whether the moved CP map follows.
- `map-alias test` refuses to start if a map is not at its default address, saves both maps first, journals
  every write, and always replays the journal at the end. Expected: the CP map reads the same at the new
  address (status registers differ), the EDID map read at 0x44 equals the old EDID map, and the lib's
  registers read back what was written (PASS line). Anything else is the answer to Q29 (it names the bytes).
- `map-alias lock` runs, in order: select Component, scan off, the recipe on the real CP, alias, wait for
  the driver. The 720×480 default is the geometry of a never-primed driver; other sizes make the
  fake timing "UNSUPPORTED" until the tool sends a matching `MWSetCustomVideoTiming` (x=0, y=0,
  cx=cxTotal=`--width`, cy=`--lines`), which it does itself from the sync info the driver reports.
  Then it reports the control word (BAR0 0x2020, nonzero = writer running), the window registers, whether
  the driver overwrote any recipe register in `--observe` seconds, and captures (`--frames 0` skips this).
  The alias stays in place afterwards; undo with `mwadc restore <journal> --reselect component` or
  `map-alias reset`.
- Things to watch: the lib's writes to "CP" now land in EDID RAM (expected; `CH1_FR_LL` is ours); a state
  that stays NONE although the fake registers read back right (the lib reads the CP elsewhere or caches);
  UNSUPPORTED that does not clear (compare the printed sync info with the custom timing).
- `--dry-run` is refused for `test` and `lock`: each step depends on reading back the previous write.
- Not compile-checked on Windows by the author (no MSVC target on the development Mac): if `build.cmd`
  fails, the new code is `mwadc/src/win/cmd/alias.rs`; the portable part (`alias.rs`) has unit tests.

### Phase 5 — VHS RF into vhs-decode

```
mwadc hdmi-donor --clock freerun-gapless --rate 40M --frames 600 --no-analyze
mwadc analyze sessions/<…> --export s16 --max-frames 600
vhs-decode -f 40.0 … sessions/<…>/lo10.s16 out          (use the exact rate printed by analyze)
```

- Exported files are unsigned codes shifted to fill 16 bits and offset to signed (`(code << (16 − bits))
  − 32768`): "uncompressed signed 16-bit" as vhs-decode wants. One file per field (`lo10`, `mid10`,
  `hi10` for RG10); which field is which ADC is decided in Phase 2/3 (feed a signal on one jack only).
- The capture tool stores whole frames; `analyze --export` concatenates them. A continuous stream is
  only as good as Phase 3's continuity result and `frames.csv` (`gap_frames` must be 0). For long
  captures `--max-frames` needs RAM (≈ 2 bytes × samples per field); a streaming writer is a next step
  (§7).
- RF goes on Component Y (Ain4) or Pb/Pr; with the HDMI donor or donor-free, all three component jacks
  are free. With an analog sync donor on Component Y (route B), use Pb/Pr for RF.

## 4. The analog inputs: impedance, filters, levels

From the ADV7842 datasheet (Rev. B, Table 3) and UG-214 §6.2.1 (Figure 9). Magewell's exact board
network is not documented; ADI's reference is the obvious starting point and the bracket jacks behave
like video inputs (75 Ω), so it is probably followed:

| Item | ADI reference / spec | Consequence |
|---|---|---|
| Input network (every Ain1–12, same circuit) | 24 Ω series, 51 Ω to ground (= 75 Ω termination), then 0.1 µF series coupling cap into the Ain pin | Jack impedance ≈ 75 Ω. A line-level audio output must drive 75 Ω; most can, at reduced level. A VCR RF test point should be buffered |
| Divider | 51/(24+51) = 0.68 | Full scale at the jack ≈ 1.1 V / 0.68 ≈ **1.6 V p-p** |
| ADC range at the pin | 1.1 V p-p around CML 0.91 V | |
| Pin input impedance, clamps off | 10 MΩ (the only statement any ADI document makes about the input with clamps off) | No internal bias is documented. Measured: the pin does not float but relaxes to a resting point ≈ 22 % up the ADC range (§4.5) |
| Clamp level when locked | Y and PC-RGB: CML − 0.12 V; Pb/Pr: CML; CVBS: CML − 0.205 V | In graphics mode (our recipe) all three channels clamp at CML − 0.12 V, i.e. RF is centred ~11 % below mid-scale. In component mode Pb/Pr would clamp at mid-scale |
| Clamp type | Component/graphics (CP): analog **voltage** clamp, automatic window; SD (SDP): **current** clamps (meant for noisy signals) | The voltage clamp is the main analog risk for RF/sine (doc 03 §5 item 2, Q2) |
| Anti-alias filter | Internal, per ADC, programmable (AFE 0x05–0x07): pass bands < 17 / 42 / 92 / 146 MHz plus finer steps; the recipe turns it **off** | At 40 MSPS a VHS RF signal (≤ ~10 MHz) is fine without it; turn it on (`--aa on`, `--set afe:0x06/0x07`) if out-of-band noise aliases |
| Bandwidth | ADCs and graphics path are rated to 170 MHz | the Component/VGA network (graphics inputs) is designed for that bandwidth. ADI eval boards sometimes add LC filters on SD (CVBS/S-video) inputs; whether Magewell does is unknown, so CVBS/Y-C may roll off earlier. Measure with a sweep (Q11) |

So: the three component jacks should be the best RF inputs (graphics-rated path, identical networks);
CVBS and S-video are the same pin network per ADI but may carry extra board filtering.

### 4.1 The analog clamp, explained

> Written before the hardware tests. Measured behaviour (§4.5): Y has a bottom clamp that adds no artefacts; Pb/Pr
> have a mid-level clamp that disturbs the signal continuously; neither acts as a timed per-line window.

**What it is for.** Each input reaches the chip through a series capacitor (the 0.1 µF above). The
capacitor blocks DC, so after it the chip no longer knows where the signal "sits"; the level drifts
with picture content. Video solves this with a reference: right after every sync pulse there is a
stretch at black level (the back porch). Once per line, during a short window there, the **clamp**
briefly connects the chip's input pin to a reference voltage. That tops up the charge on the
capacitor so black always lands at the same ADC code. Outside the window the pin is left alone and the
signal passes through unchanged.

```
   jack ── 24 Ω ──┬── 0.1 µF ──┬── ADC
                 51 Ω          │
                  │       clamp switch ── reference voltage
                 GND      (closes for a short window once per line)
```

**Why it matters here.** The chip keeps opening that window once per line of its own (free-running
or donor) timing, but our signal has no black level there. Whatever the sine or RF happens to be at
that instant gets pulled to the reference, which shifts the whole following line by that amount:

- **10 kHz sine:** successive lines catch the sine at different points, so each line is shifted
  differently. The result looks like a staircase or a chopped, heavily high-passed sine, with energy at
  the line rate and its harmonics. This is why the 10 kHz test is a good first test.
- **VHS RF (MHz):** less bad than the sine. The clamp window lasts microseconds, i.e. many RF cycles, so
  the clamp mostly sees the RF's *average*. The per-line error is roughly the unbalanced part of the
  last partial cycle, a fraction of the amplitude, worst for the slowest component (colour-under at
  ~629 kHz, period 1.6 µs, about one window long). The samples inside the window are still dragged
  towards the reference, and the residual per-line steps cost headroom. How large all this is depends on
  the window length and clamp strength, both undocumented: Phase 3 measures it.

How bad it is depends on how strong the clamp is: a strong one corrects the full error every line; a
weak one only nudges, which averages out to almost nothing. The datasheet quotes clamp levels "when
locked", so it may even behave differently or stop in forced free-run. Neither is documented, so
Phase 3 measures it.

**Can something in front of the jack fix it? Basically no, and here is why.** The clamp acts on the
chip side of the card's own capacitor. Anything external only changes what arrives at the 75 Ω
termination:

| External idea | Effect |
|---|---|
| Series resistor or capacitor in front | The card's 51 Ω to ground stays behind it, so the clamp still sees at most ~75 Ω and acts just as fast. You only lose signal |
| Adding a DC offset / bias | Blocked by the card's capacitor |
| Active buffer / amplifier | Useful for level and for driving 75 Ω (VCR test points, line outs), but it does not change the clamp, whose behaviour is set by the on-board network |
| Gating the RF to 0 V during the clamp window | Would work in principle: the clamp then always sees "silence". But the window follows the chip's line timing, which is not on any external pin. Only possible with an analog sync donor (route B): one sync generator drives both Component Y and an analog switch that mutes the RF for a few µs per line. Complex; those samples are lost anyway. Last resort |

**What using Pb/Pr changes.** Only *where* the clamp puts the signal, not whether it disturbs it.
In component mode the chip clamps Pb/Pr to mid-scale (colour-difference signals swing both ways) and Y
lower, to CML − 0.12 V (black sits near the bottom of the range). In graphics mode, the recipe's
default, all three channels are clamped like Y. For a symmetric RF signal, mid-scale gives the most
headroom, so "Pb/Pr in component mode" is worth testing (`--no-graphics --set io:0x01=0x81`, plus a
suitable VID_STD). It improves centring, not the per-line disturbance.

**What can actually help**, in order:

1. Measure (Phase 3). It may be weak, or off in free-run.
2. **Switch it off with `VOLTAGE_CLAMP_EN`** (IO 0x30 bit 7, §4.2): `--voltage-clamp off`. This is the
   best candidate.
3. Move the analog clamp window with the registers UG-206 documents (next paragraph): `--anvc
   START,DURATION`. First try a start beyond the end of the CP line (e.g. `--anvc 8191,1` with 720- or
   2048-sample lines), so the window may never open. Also dump the AFE/CP maps in CVBS mode (current
   clamps) and in component mode and diff them (`mwadc input cvbs`, `mwadc i2c dump afe cp`, then
   `input component`, dump again).
4. Software correction (`analyze --export s16 --line-dc`) is **not distortion-free**: the per-line
   mean contains a little of the signal itself (e.g. the ~629 kHz colour-under over an 18 µs line), and
   the samples inside each clamp window are damaged and cannot be recovered. A diagnostic aid, not a fix.
5. External gating (table above), only if 1–4 fail.
6. Board modification (§4.3), if the clamp turns out to matter and no register disables it.

A custom FPGA bitstream (doc 08) does **not** avoid this: the clamp is inside the ADV7842, whatever
reads its output.

**What the documentation says (checked).**

- **UG-214** (hardware guide) has no register for the analog voltage clamp: every clamp control it
  lists (`CLMP_*`, `CLAMP_AVG_FCTR`, `IGNR_CLMP_VS_MAR_*`, `CP_CLMP_EN` in a block diagram) belongs to
  the *digital* fine clamp after the ADC. It only says the analog clamp works automatically, with its
  window "changed automatically depending on PRIM_MODE and VID_STD" (Figure 109).
- **UG-206** (the "I2C Register Maps" software guide, `vendor/UG-206.pdf`, p. 126/134) documents the
  window:

  | Field | Registers | Meaning (UG-206) |
  |---|---|---|
  | `CP_ANVC_POS_START[12:0]` | CP 0xC9[7], 0xCA[7:4], 0xC6 | "Start of window for Analog Voltage Clamp Measurement (New Clamping Scheme)", default 0 |
  | `CP_ANVC_POS_DURATION[7:0]` | CP 0xC7 | "Duration of the window for Analog Voltage Clamp Measurement", default 0 |
  | `CP_DFC_POS_START[12:0]` | CP 0xC9[6], 0xCA[3:0], 0xC8 | start of the *digital* fine clamp window |
  | `DIS_AUTO_PARAM_BUFF` | CP 0xC9[0] | free-run timing from buffered HDMI measurement vs PRIM_MODE/VID_STD |

  No enable/disable bit is documented, and neither is how "New Clamping Scheme" is selected (perhaps a
  non-zero duration). Units are presumably CP clocks from HS. So CP 0xC8, which the Magewell driver writes
  per timing, is the **digital** clamp window (the custom timing's `byClampPos`). CP 0xC3, the other
  register it writes, is "CP coast control" according to mainline Linux (0x39 graphics, 0x33
  component/HDMI, from ADI's Register Settings Recommendations): it controls the sync PLL, not a clamp.
- **AFE 0x0C / 0x12** ("ADI recommended" in mainline Linux) are in neither guide. They come from the
  separate *ADV7842 Register Settings Recommendations* (`vendor/ADV7842_Recommended_Settings_Rev1.8_17th_November_2010.pdf`,
  §2.3 and §3.1, and Rev 2.0 of Oct 2013, same analog content; from ADI's
  [Design Support Files](https://ez.analog.com/video/a/documents/do9036/adv7842-design-support-files)).
  Rev 1.8 gives `4C 0C 1F` and `4C 12 63` "(ADC Range improvement)" for **all** digitizer and SDP modes,
  and its table of otherwise undocumented registers names AFE 0x0C "CP Core Gain controls", CP 0xC3 "CP
  coast control" and CP 0xC9 "CP Free Run control". The HDMI-mode values 0x0D/0xFB ("ADC noise shaping
  filter controls") that Linux also applies come from the *ADV7604* Recommendations Rev 2.5
  (`vendor/ADV7604_RecommendedSettings_Rev2.5.pdf`): the "Rev 2.5, June 2010" Linux cites is that
  sibling's document, so those values are unverified for the ADV7842. These are ADC settings, not clamp ones. The digitizer values
  (0x0C = 0x1F, 0x12 = 0x63, plus CP 0x3E/0x40/0xC3) are now part of `mwadc`'s recipe, because the HDMI
  donor route otherwise leaves the HDMI-mode values (0x0D/0xFB) on the ADCs.
- The ADV7842 Recommendations (Rev 1.8 and 2.0) have **nothing** on the analog clamp beyond the
  sync-stripper clamp filter (AFE 0x15, for the sync slicer, not the ADC inputs). Among the ADV7842's
  own documents the UG-206 window is the only handle; the enable bit was found via the ADV7604 (§4.2).
- **Gain.** UG-206 confirms the 2.8 format (0x100 = unity). The Recommendations document advises manual
  gain **0x320 (×3.125) for full-range output** and 0x2A8 for limited range, "configured for the ADI
  evaluation board". 0x320 is exactly what the Magewell driver writes. So at `mwadc`'s unity default a
  full-scale input may fill only about a third of the output code range. Phase 3 should compare
  `--gain unity` with `--gain keep` (driver's 0x320): look at min/max codes at clipping and the number of
  distinct codes.

**"Clamp level (when locked)".** This is a hint, not evidence, that the clamp is idle in forced
free-run. "When locked" most likely describes the level the clamp *loop* settles to once it has
locked onto the signal, i.e. a spec condition, not "the clamp only runs when the CP is locked".
Also, with the HDMI donor in `line-locked` mode the CP *is* locked. Phase 3 settles it: no per-line
steps on the 10 kHz sine in `freerun-gapless` means no problem.

**Two ADCs with different timing, keeping the clean parts?** Doesn't work, and the shared framebuffer
is not the reason. All three ADCs belong to the one CP, which has a single line timing, so all clamp
windows open at the same instant on every channel. Routing one jack to two ADCs is worse: both clamps
act on the same pin and the same coupling capacitor. Even with the signal split onto two jacks, both
copies would be disturbed at the same moment.

### 4.2 Switching the analog clamp off: `VOLTAGE_CLAMP_EN` (IO 0x30 bit 7)

Found by looking at the ADV7842's siblings rather than its own manuals.

**The ADV7604** (same component processor and graphics digitizer, with HDMI but without the SDP) documents
it in its hardware manual (`vendor/ADV7604 HW RvF Aug'10.pdf` §6.2.3, §9.4, §10.16):

- `VOLTAGE_CLAMP_EN, IO Map, Address 0x30, [7]`, and `CURRENT_CLAMP_EN, IO Map, Address 0x30, [3]`.
- Its ESDP mode (robust sync for VCR-like signals) explicitly does "Set VOLTAGE_CLAMP_EN to 0, set
  CURRENT_CLAMP_EN to 1" and turns the voltage clamp back on when leaving ESDP. So the voltage clamp
  *can* be off while the CP digitizes. ESDP is the same idea as ours: an unstable time base that must
  not be voltage-clamped.
- Its description of the clamp matches §4.1: the analog voltage clamp (ANVC) "changes the charge on the
  input coupling capacitor"; the digital fine clamp (DFC) subtracts a measured value.
- It also has an external-clamp mode (CLAMPIN pin, `EXT_VCLMP_*`, PRIM_MODE 1 with VID_STD 0x12/0x18).
  The `CP_ANVC_POS_*` window registers belong to that machinery (regeneration of an external clamp
  pulse). On the ADV7842, which has no CLAMPIN or EXT_CLK pin, `--anvc` may therefore have no effect.

**The ADV7842** shows the same register without naming the bits:

| Evidence | ADV7604 | ADV7842 |
|---|---|---|
| IO 0x30 reset value | 0x88 (API header `VRX_REG_IO_30H_DEF`) | 0x88 (UG-206) |
| IO 0x30 bit 7 | `VOLTAGE_CLAMP_EN`, default 1 | undocumented, default 1 |
| IO 0x30 bit 3 | `CURRENT_CLAMP_EN`, default 1 | undocumented, default 1 |
| IO 0x30 bit 4 | `PIXBUS_MSB_TO_LSB_REORDER` | same |
| CP 0xC5 bit 4 | `EXT_VCLMP_REGEN`, default 1 | undocumented, default 1 (0xC5 = 0x91) |
| ADI API library Rel 1.55.2.1 | `HAL_EnVoltageClamps()` writes IO 0x30 bit 7 | `ADIAPI_RxAfeEnVoltageClamps()` exists, but `VRX_set_VOLTAGE_CLAMP_EN(a)` is an **empty macro** under the comment "To be added to library" |

(API libraries: `vendor/ADV7842_API_Library.exe`, `vendor/ADV7604_API_Library.exe`, from the
docs.ampnuts.ru mirror of ADI's "related data". They are installers wrapping an MSI/CAB of C source:
`innoextract` or `7zz x` on the .exe, then `7zz x Data1.cab`. Do not run them.)

**What ADI probably did.** The ADV7842 is the ADV7604's component processor and digitizer plus the SD
decoder, built on the same register database. The bits are almost certainly there. The ADV7842 manuals
and API were generated from a less complete database, and ADI left the function in the API with a
placeholder ("to be added"), not a "not supported". The ADV7842's own SDP needs current clamps and the
CP voltage clamps, and its block diagram shows an ESDP sync-extract block too, so the same switch must
exist internally. This is strong circumstantial evidence, not proof; only the hardware can confirm it.

**AFE 0x01, the analog power-down byte.** ADI's ADV7604 documents name its blocks without a bit map:
- `4C 01 FE`: "Power down ref buffer/bandgap/clamps/sync strippers/input mux/output buffer" (all on
  in HDMI mode). This is the ADV7604 Recommendations Rev 2.5; ADV7842 Rev 2.0 has the same write as
  "Power down ADC circuitry".
- `4C 01 2E` (bits 1, 2, 3, 5): "Power [down] clamps/input mux/output buffer, keep ref buffer, bandgap
  and sync strippers alive" (ADV7604 API library, HDMI table).
- `0xC0` for "ADC circuitry up", `0x86` for down (ADV7604 API power function).
- The Magewell driver writes 0x06 (bits 1 and 2) in VGA/component mode while digitizing. So bits 1 and 2
  are neither the input mux nor the output buffer, and bits 3 and 5 are the candidates for a separate
  clamp power-down. This is a second, cruder way to switch the clamp off (Phase 3).

**What the input does with the voltage clamp off: not documented.** The only statement in any ADI
document is the datasheet's "Input impedance, clamps switched off: 10 MΩ". Neither chip's manual shows
an internal bias resistor: the ADV7604 input diagram has pad → input buffer → sample-and-hold → ADC,
with the voltage clamp as the only element that sets the DC level. The ADV7842 has no CML (mid-scale)
pin, only the decoupled REFP/REFN reference outputs. So the most likely outcome is that **the pin
floats**: the coupling capacitor keeps whatever charge the clamp last left, and leakage moves it slowly.
With nA leakage into 0.1 µF that is ~10 mV/s, i.e. the level could wander out of the ±0.55 V window
within tens of seconds. If instead the 10 MΩ ends at an internal mid-scale bias, it is ideal: an AC
input with a ~0.16 Hz high-pass (10 MΩ × 0.1 µF) and no per-line disturbance.

`analyze`'s `frame DC` over a long capture (`--frames 600`, ~5 s at 720×480/40 MSPS) tells which.
Remedies if it drifts:
- periodic re-centring during capture (§4.4, `--recenter`): turn the clamp on for a millisecond every
  few seconds;
- try the current clamps (`--current-clamp on`): weaker, designed for SD signals; whether they act in CP
  mode without ESDP is unknown;
- the bias network of §4.3: two resistors per input, a permanent fix.

### 4.3 Board modifications: coupling capacitor, bias network

Not under our control: the clamp switch sits between the Ain pin and an internal reference inside the
ADV7842, so no trace can be cut to disconnect it. What *can* be changed is the series coupling
capacitor between the input divider and the Ain pin (0.1 µF in ADI's reference; Magewell's value and
location are unverified: look for one small series capacitor per input trace close to the ADV7842).

The lasting per-line offset exists only because that capacitor *stores* the clamp's correction until
the next window. The clamp closes a switch (some resistance R_sw) to the reference for a short window.
Each window moves the capacitor voltage by roughly `error × (1 − e^(−t_window / ((R_sw + R_src) × C)))`,
with R_src ≈ 16 Ω (24 Ω ‖ 51 Ω plus source).

| Change | Per-line offset | Glitch inside the window | DC level |
|---|---|---|---|
| stock 0.1 µF | possibly large fraction of the error every line | `error × R_src / (R_src + R_sw)` | set by the clamp |
| **larger cap, e.g. 10–22 µF** | ~100–200× smaller: the clamp now averages over hundreds of lines and behaves like a very slow DC restore (high-pass corner ~ line rate / (2π × lines averaged), i.e. tens of Hz) | unchanged, small if R_sw ≫ 16 Ω | still self-centring |
| cap replaced by 0 Ω (DC coupling) | none: nothing stores the correction | same as above | must be supplied by the source: bias the input so the pin sits at mid-scale (CML 0.91 V at the pin, ≈ 1.34 V at the jack through the divider, ≈ 18 mA into 75 Ω) |

**Bias network after the capacitor (for use with the clamp off).** If the input floats with the clamp
off, the standard fix for an AC-coupled ADC input is a resistive bias from the Ain pin (the chip side of
the coupling capacitor) to a mid-scale voltage:

```
   jack ── 24 Ω ──┬── 0.1 µF ──┬────────────── Ain pin (ADV7842)
                 51 Ω          │
                  │          R_b 10–22 kΩ
                 GND           │
                         V_bias ≈ 0.9 V ──┬── (shared by all three inputs)
                                         C_f 10 µF
                                          │
                                         GND
   V_bias from an analog 3.3 V rail: 3.3 V ── 36 kΩ ──┬── 13.7 kΩ ── GND   (0.91 V, ~10 kΩ source)
```

- **What it does:** it holds the pin's DC level at mid-scale permanently, together with the coupling
  capacitor forming a high-pass of `1 / (2π × R_b × 0.1 µF)`: 160 Hz with 10 kΩ, 72 Hz with 22 kΩ.
  That is fine for the 10 kHz test and far below VHS RF (colour-under ~629 kHz, FM 1–10 MHz). It loads
  the signal negligibly: the pin's AC source impedance is ~16 Ω through the capacitor, against kΩ.
- **It only works with the voltage clamp off.** With the clamp still on, each window would force the
  capacitor and the bias would only pull it back with a 1–2 ms time constant: the per-line steps
  remain.
- **Accuracy:** mid-scale only needs to be within a few tens of mV of CML (0.91 V; ADC window ±0.55 V);
  1 % resistors are plenty. C_f filters rail noise into the bias. Any quiet analog rail on the card works
  with a matching divider.
- **Alternatives:** deriving 0.9 V from the chip's REFP/REFN outputs through two equal high-value
  resistors (their midpoint is near CML) avoids a rail, but loads the ADC reference: not recommended.
  Or replace the coupling capacitor with 0 Ω and supply the DC from outside, as in the table above.
- **Effort:** three inputs × one resistor at the Ain side of each coupling capacitor, plus one divider
  and capacitor. Reversible, but a board modification (doc 01 rule), so only after Phase 3 shows that
  the input floats.

The larger capacitor is the simpler choice if the clamp has to stay on: self-biasing, no external DC, reversible. The glitch inside the
window remains in every variant. How big it is depends on R_sw, which is unknown. The 10 kHz test on
the stock board gives the per-line correction fraction and the glitch size, and from those follows the
capacitor value needed. This breaks the "no hardware modification" rule of doc 01, so it is a fallback.

**Update after the hardware tests (§4.5).** The input does not float: with the clamp off it relaxes (τ ≈ 25–30 s)
to a resting point ≈ 22 % up the ADC range. If the coupling capacitor is the reference 0.1 µF, that time constant means
the pin's internal pull is equivalent to ≈ 250 MΩ. That changes the case for the bias network:

- **Why it is worth doing:** the resting point is what limits the clamp-off swing to ≈ 444 of 1024 steps per channel.
  A bias to mid-scale moves it to ≈ 512, giving ≈ ±500 steps (the full range, ≈ 10 bits on Y) on every channel,
  with the clamp off and no re-centring. This is the hardware fix for two full-range RF channels.
- **Resistor value:** the bias only has to beat ≈ 250 MΩ, so **47–100 kΩ** is plenty (centring error < 0.05 %).
  With 0.1 µF that is a 16–34 Hz high-pass and a 5–10 ms settling time, harmless for RF. A larger R also loads the
  bias divider less, so one divider can feed all three inputs.
- **Where the bias voltage comes from (on the card).** One resistor per input goes from the Ain side of its
  coupling capacitor to a shared bias node at ≈ 0.91 V with a 10 µF capacitor to ground. No board rail is at 0.91 V,
  so the node is made once:
  1. **Half the ADV7842's 1.8 V analog supply (simplest):** 2 × 100 kΩ from AVDD to ground, tapped at an AVDD
     decoupling capacitor next to the chip. 0.90 V, about 10 codes off-centre; the 10 µF gives a 0.5 s filter
     against supply noise.
  2. **Midpoint of REFP/REFN:** 2 × 220 kΩ between the ADC reference pins (at their decoupling capacitors). Tracks the
     ADC's own mid-scale exactly; draws ≈ 1 µA from heavily decoupled pins, negligible at these values.

  Avoid the FPGA's DDR termination/reference voltages (switching noise) and unfiltered digital rails; an external
  source is blocked by the coupling capacitor anyway. Before soldering, measure AVDD, REFP and REFN on the powered card
  (their average is the true target) and locate the coupling capacitors (Q35). Crosstalk through the shared node is
  negligible: a signal on one pin moves the node by Z_C / 100 kΩ (10 µF: 16 Ω at 1 kHz, 0.016 Ω at 1 MHz), and that
  ripple reaches another pin divided again by 16 Ω (the pin's AC source impedance) / 100 kΩ: about −150 dB at 1 kHz,
  less at RF. Use a ceramic capacitor (low ESL); separate dividers per input are not needed.
- **Signal integrity:** the resistor hangs on the chip side of the coupling capacitor, where the RF's source impedance
  is ≈ 16 Ω; 100 kΩ in parallel changes nothing, and its thermal noise is shunted by the same 16 Ω. The added part
  and pad add ≈ 1 pF, irrelevant at 10 MHz. Use a filtered rail (C_f) so rail noise does not leak in.
- **Bias voltage:** the target is the ADC's mid-scale at the pin (CML ≈ 0.91 V per datasheet). Verify on the card:
  measure CML (or the pin with the clamp on and Pb/Pr selected, which the mid-level clamp holds near mid) with a
  high-impedance meter, or use a trimmer and centre the clamp-off resting level in a capture.
- **Does it need a switch?** Not if the card is only used for RF capture with the clamp off. With the stock driver
  (clamp on, normal video) the card keeps working as designed: Pb/Pr clamp to mid-scale, the same point the bias pulls
  to, so nothing fights; on Y the bias pulls the clamped black level (≈ 0.12 V below mid) up by ≈ 0.8 mV per 64 µs
  line (0.12 V × 64 µs / 10 ms), under one code, and the clamp resets it every line. HDMI, CVBS and S-video are not
  touched when only the three Component inputs are modified. So probably no switch is needed at all. If one is wanted anyway, put an
  analog switch (e.g. a TS5A3159-class part, or a jumper) in the bias branch, not in the signal path, so its
  capacitance and on-resistance do not touch the RF. Control candidates on the stock card, all unverified:
  - **ADV7842 HPA_A/HPA_B** (hot-plug assert outputs): on the ADV7604 family they are I2C-controllable
    (`HPA_MANUAL`, `HPA_MAN_VALUE_x`). If Magewell drives the HDMI connector's HPD line (pin 19) from them, that pin
    becomes an I2C-controlled logic output reachable from outside through an HDMI plug. Check by toggling the bits and
    measuring HDMI pin 19.
  - **ADV7842 INT1/INT2**: ADV7604-family parts can force an interrupt for test (`MPU_STIM_INTRQ`), which would make
    INT a software-driven output. The pin is wired to the FPGA, so it is only reachable on the PCB.
  - **FPGA pins** (LEDs, unused I/O): only with a custom bitstream (doc 08).
- **Effort:** three resistors at the Ain side of the coupling capacitors, one divider plus filter capacitor. Reversible.
  Still a board modification (doc 01), but now the measured motivation is clear.

### 4.4 Periodic re-centring during capture (clamp off, pulsed)

Idea: keep the voltage clamp off, and only now and then (ideally in the VBI of the recorded video, which
the decoder can locate) let the clamp pull the input back to mid-scale.

**Not via another input.** A tempting variant: switch the mux to a connector that sits at mid-scale (an
external divider), clamp there, switch back. That does not reach the RF input. The ADV7842 has 12 input
pins but only 4 clamps, one per ADC, *after* the input mux (datasheet block diagram: mux → clamp →
ADC). The clamp only acts on the pin currently selected. While the mux points elsewhere, the clamp
recharges *that* pin's coupling capacitor; the RF pin's capacitor is disconnected and keeps its charge.

**Directly on the RF input it works.** Leave the mux on the RF pin and turn the voltage clamp on briefly.
Over a few clamp windows (one per CP line, ~55 per ms at 55 kHz lines), the clamp averages the RF
(§4.1), so it re-centres on the RF's mean. During the VBI the RF is a steady carrier (sync tip /
blanking), the easiest case.

**Timing.** Hitting the ~1.3 ms VBI (≈ 20 lines) of every 20 ms field reliably from Windows user mode is
not realistic. Each register write goes through `DeviceIoControl`, the driver and the FPGA's I2C master,
with millisecond-level scheduling jitter. And the decoder sees the data only after capture and DMA
latency, so it would have to predict the next VBI. Prediction is possible (field timing is regular and
the sample clock is known), but an occasional miss would put a disturbed stretch into active video.

**How often is needed is the real question.** If the input floats on leakage (~10 mV/s for nA into
0.1 µF, §4.2), re-centring every few seconds is plenty, and one short disturbance every few seconds,
wherever it lands, is comparable to a tape dropout. Re-centring once per field is only needed if the
drift is fast, and then the §4.3 bias network is the better fix anyway.

**In the tool:** `--recenter EVERY_S,HOLD_MS` (with `--voltage-clamp off`) sets IO 0x30 bit 7 for
HOLD_MS every EVERY_S during observe and capture, then restores the register. Each pulse is logged with
the card's device time (100 ns units), the same clock as `frames.csv`'s `start_100ns`, so the affected
frames can be located. Not synchronised to the VBI: that would need the decoder in the loop (§7).

**Dual-input flip-flop (one signal on two jacks, recharge whichever copy is idle).** Not workable with
the known controls. The voltage clamp is switched by one global bit (IO 0x30 bit 7 on the ADV7604;
nothing per channel is documented), and all clamp windows open at the same instant (one CP line
timing). To recharge copy B its pin must be selected by an ADC with the clamp on, and at that moment
every digitizing ADC is clamped too, including the one carrying copy A. So during a recharge there is
never a clean copy: this behaves like the single-input pulse above, plus a splice at every switch.

**The only faint lead is AFE 0x01: its "clamps" power-down might turn out to be per channel.** ADI only
names the blocks (§4.2), not the bits. If one of the AFE 0x01 bit tests in Phase 3 removes the clamp on
*one* channel only, the flip-flop becomes possible without any mux switching: digitize both copies
continuously on two of the three CP channels (RG10 carries all three anyway), recharge the copy not
in use, and pick the clean stream per segment in software. Practicalities then: split with a
distribution amplifier (one buffer, two back-terminated 75 Ω outputs) or accept the 6 dB loss of a
passive splitter, and calibrate gain/offset between the two paths (different coupling capacitors and
ADCs) so the splices don't step.

**Why not the 4th ADC.** ADC3 exists for SCART: UG-214 Table 7 routes SCART CVBS to ADC0 and R/B/G
to ADC1/ADC2/**ADC3**, all processed by the SD decoder and mixed by the fast-blank switch (UG-214
§6.9). The component/graphics path we capture from has only channels A/B/C = ADC0–2, so ADC3's
samples never reach the raw output.

### 4.5 Measured on hardware (2026-11-19): clamp behaviour, usable swing, two RF channels

Measured with audio tones (1–15 kHz, Focusrite line out) on the Component jacks of two cards, single-tone sweeps
with the clamp on and off (IO 0x30 bit 7 toggled live). Numbers in doc 09 ("Hardware log"), traces in
`captures/2026-11-19/` (README, Audacity labels, interactive viewer). This replaces the predictions of §4.1–§4.4
where they differ: the clamp is not a timed per-line window, and the input does not float towards a rail.

**Terms.**

- **Trough:** the lowest point of each wave cycle.
- **ADC floor / top:** the lowest and highest input voltage the ADC can digitise; beyond them the waveform goes flat.
  The ADC has 1024 steps (10 bits kept of 12) between floor and top.
- **Output codes 0–1023 are a window** onto the ADC's steps, and the CP offset registers (CP 0x77–0x7A) slide that
  window. With `mwadc`'s default `--offset mid` (A = 0x200, +512) the ADC floor of ADC0 lands at output code 226
  (measured: a 1.0 FS tone with the clamp off goes flat exactly at 226). So the window currently shows the ADC from
  its floor up to code 1023, about 800 of its 1024 steps, and the top ~226 are cut off. Offset A ≈ 0x11E would map
  the ADC range onto 0–1023 exactly (register change, not yet done).
- **Resting level:** where a clamp-off input settles. It relaxes exponentially (τ ≈ 25–30 s) to a fixed point and
  stays there (measured over 7 min): Y ≈ 443–448 output codes on both cards, i.e. ≈ 222 steps above the ADC floor,
  about 22 % of the way up the range, not the middle. The resting point is analog (where the coupling capacitor's
  charge settles against the pin's internal leakage), so the digital offset cannot move it relative to the ADC range.

**The clamp differs per channel** (graphics mode, `mwadc` recipe):

| Channel | Clamp on | Clamp off |
|---|---|---|
| Y / ADC0 (Ain4, green) | Bottom ("sync-tip") clamp: every trough is held at ≈ 244 steps above the floor (output ≈ 470) and the wave hangs upward from it, so DC = trough + amplitude. Adds nothing measurable: >1 MHz residual, <20 kHz residual and per-line wander equal the clamp-off values at every level | Clean; settles to its resting level |
| Pb, Pr / ADC1, ADC2 | Mid-level clamp that keeps pushing on the signal: per-line wander and glitch bursts (median 46 samples, up to 1400), growing with level from the smallest signal tested (2.3 → 19 codes rms per-line). Same with Y silent, so not crosstalk. Not repairable by interpolation | Clean; settles to its resting level (≈ 20 % up the range, board-dependent) |

The clamp is one switch (IO 0x30 bit 7) for all channels: it cannot be on for Y and off for Pb/Pr.

**Usable swing**, in ADC steps out of 1024:

```
ADC range (1024 steps):  floor ─────────────────────────────── top
                         0     222                            1024

clamp off, any channel:  │◄─222─►●◄─222─►│                          ● = resting level
                         symmetric swing limited by the floor: ~444 steps

clamp on, Y only:              244 ▲~~~~~~~~~~~~~~~~~~~~~~~~~▲ 1024
                         trough held at 244, wave grows upward: ~780 steps
```

- Clamp off: an RF signal is symmetric around its resting point, which sits ≈ 222 steps above the floor, so the swing is
  ±222 ≈ **444 steps (43 % of the range, ≈ 8.8 bits)**.
- Clamp on, Y only: 1024 − 244 ≈ **780 steps (76 %, ≈ 9.6 bits)**. The ADC top has not been observed directly (the
  Focusrite cannot drive that far); 1024 steps is the nominal span.

**Pb and Pr are 9-bit in RG10.** Their lowest bit is always 0 and at gain 0x100 they have 2× scale: the window shows
half of their ADC range at one output code per ADC step (offsets B/C move in 2-code steps). Gain 0x080 shows the whole
range, but the low bit stays 0. For a clamp-off signal (≈ 440 steps) the 2× scale is the better choice: the signal fits
in the half range and keeps full resolution. Y is the only channel with 10 bits over its whole range.

**Two RF channels** (video + hi-fi audio, or S-video Y + C):

| Setup | Channel 1 (Y) | Channel 2 (Pb or Pr) |
|---|---|---|
| Clamp on | ≈ 780 steps, clean | Mid-clamped but disturbed (glitches, line wander): **not usable** |
| Clamp off | ≈ 444 steps, clean | ≈ 440 steps, clean |
| Clamp off + short re-centring pulses in the VBI (§4.4) | pulses re-seat Y's trough (towards ≈ 780) | pulses pull Pb towards mid-scale (towards the full range); disturbance only inside the pulses |

**Recommendation now:** clamp off, RF on Y and Pb (or Pr), ≈ 440 steps each (≈ 8.8 bits), no artefacts, no timing
tricks. Later, for more range: VBI-timed re-centring (feasible: one I2C write 317 µs median / 740 µs p99, device clock
readable in 6 µs, VBI ≈ 1.3–1.6 ms, capture latency predictable), or the bias network of §4.3, which gives both
channels the full range with the clamp off.

**Not yet verified:** the ADC top (shift the offset so the floor is at code 0, drive Y hotter); whether a large or
MHz signal moves the resting level or interacts with Y's bottom clamp (all tests so far were kHz tones); the input
bandwidth (§4.6).

### 4.6 Input bandwidth: jack, breakout cable, card

Signal path: RCA jack → breakout cable → HD15 (VGA-style) plug → card trace → ADI-style input network (series
resistor, 75 Ω termination, coupling capacitor) → Ain pin → internal anti-alias filter (off in the recipe) → ADC.

- **Connector and cable.** The same HD15 connector and breakout carry VGA/component video with pixel clocks of
  100–200 MHz in their normal use. Short coax breakouts are flat far beyond VHS RF (≤ 10 MHz). If the breakout's
  conductors are not individually shielded, crosstalk between two RF channels at MHz is the more likely limit than
  bandwidth: measure it (signal on one jack, look for it on the other) before relying on two channels.
- **Card.** The component inputs feed the graphics digitizer, which is rated to 170 MHz; component HD video
  (1080i/720p, 74.25 MHz pixel clock, ~30 MHz luma bandwidth) must pass, so no low-pass near VHS RF frequencies is
  expected on these three jacks. ADI's reference puts no filter on graphics inputs; their evaluation boards sometimes add
  LC filters on the SD inputs (CVBS, S-video), so those jacks may roll off earlier.
- **S-video and CVBS jacks.** They reach the same ADCs through the same mux (S-video Y → Ain10, C → Ain12,
  CVBS → Ain11), so the chip can digitise them raw like the Component pins. Two differences: the board may filter
  them (ADI's evaluation boards add LC low-passes on SD inputs; the idle pin sweep showed Ain10/Ain11 with a different
  level and less noise than the open Component pins, std 0.6 vs 1.5 codes, which fits a filter or a different
  network), and they are measured nowhere yet (Q11). For capturing S-video raw (Y + C for a software decoder), a
  mini-DIN → 2 × RCA adapter into the Component Y and Pb jacks avoids both questions.
- **ADV7842.** The internal anti-alias filters (AFE 0x05–0x07) are off in `mwadc`'s recipe; the lowest setting is
  ~10–17 MHz and could be turned on against out-of-band noise.
- **Measured so far:** nothing above ~1 MHz (the Focusrite's images at 96–400 kHz arrive at the expected levels).
  A cheap bandwidth test without a generator: feed a fast logic edge (a Raspberry Pi or microcontroller GPIO through an
  attenuator to ≈ 0.5 V) and measure the 10–90 % rise time; bandwidth ≈ 0.35 / t_rise. At 40 MSPS one sample is 25 ns,
  so this resolves bandwidths up to ~10 MHz; use 100–160 MSPS (Y16) for more.

## 5. Sample-rate recommendations

The sample clock is `PLL_DIV × 28.63636 MHz / CH1_FR_LL`, and gapless capture needs `PLL_DIV` = capture
width. Rates for vhs-decode:

- **40 MSPS** is vhs-decode's default and plenty for VHS/S-VHS/Video8 FM RF (≤ ~10 MHz). Use it first
  everywhere.
- 40.000 MSPS exactly needs `width/CH1_FR_LL = 88/63`, i.e. a width that is a multiple of 88 (704,
  1408, 1760, 1936). With 720 the nearest is **40.035 MSPS** (+882 ppm), which is fine (pass the exact
  rate to vhs-decode with `-f`). 28.636 MSPS (4×fsc) and 35.795 MSPS (5×fsc) are exact at width 720.
- Above ~74 MHz the ADV7842 is only specified at the 9-bit level (12-bit INL/DNL is given at
  27/54/74.25 MHz). The stock path keeps 10 bits anyway.

| Combo | Format | Data at 40 MSPS | Recommended | Max worth trying | Limit |
|---|---|---|---|---|---|
| 1 ch, no donor (720×480 template) | y16 or rgb10 (use one field) | 80 / 160 MB/s | 40 MSPS | ~75 MSPS | 720-sample lines → line rate ≤ ~110 kHz (assumed CP PLL range) |
| 3 ch, no donor (720×480) | rgb10 | 160 MB/s | 40 MSPS | ~64 MSPS (256 MB/s) | line rate, then PCIe |
| 1 ch, HDMI donor, wide window (e.g. 1920×1080 donor, freerun-gapless) | y16 | 80 MB/s | 40 MSPS | ~100 MSPS | ADC performance; PCIe allows ~170 in Y16 |
| 3 ch, HDMI donor, wide window | rgb10 | 160 MB/s | 40 MSPS | ~85 MSPS (340 MB/s) | PCIe Gen2 ×1 |
| any, HDMI donor `line-locked` | rgb10 | — | donor pixel clock (e.g. 800×600@60 = 40.000 MHz) | ≤ 166 MHz | gaps of htotal − width per line |

`mwadc plan --width 720 --lines 480 28.63636M 40M 64M 75M` prints the exact settings and warns when
the line rate leaves the assumed range. Frame rate matters for the host too: 720×480 at 40 MSPS is
116 frames/s, each a separate SDK capture call; `frames.csv` (`read_us`) shows whether the host keeps
up. Wide donors give fewer, larger frames.

Y16 is listed because it halves the bandwidth, but which ADC appears as "Y" when the SDK converts
RGB-in to Y16 is not known (it may be a matrix of all three); start with rgb10 and pick a field.

## 6. If something fails — what each result means

| Observation | Meaning | Next |
|---|---|---|
| KS calls fail with 1168/1170 | hidden properties absent in this driver build | check `tools/re/ks_property_sets.py` against the installed `.sys`; try driver 4323 exactly; Linux route as fallback |
| I2C works, BAR0 fails | only route D/B possible (no prime/replay) | continue with Phase 2/3 |
| hdmi-donor: state drops to NONE/UNSUPPORTED after the switch | Q20 negative: CH1_FCL/HDMI sync measurement depends on PRIM_MODE | try `--clock line-locked` and `--no-graphics` variants; else route B (analog donor on Component Y) |
| frames identical | status image or stalled writer | check the slot index path; `status` ctrl word; `newest_buffered` advancing? |
| HDMI picture visible in data | CP still processing HDMI | check IO 0x01/0x00 readback, AFE 0x00 power, `--set` variants |
| `driver overwrote …` lines | the lib re-programs on some event | `--reapply`, and note which event (notify lines in the log) |
| continuity: constant k > 0 per line | window narrower than the CP line (blanking) | window registers (`bar0 read 0x2024`), check `freerun-gapless` geometry, Q14 |
| continuity: k ≈ 0 inside frames, ≠ 0 at frame boundaries | per-frame gap (vertical blanking or slot hand-over) | V window registers, frame-rate check |
| skipped frames (`gap_frames`) | host too slow for the frame rate | larger frames (wide donor), fewer channels, `--newest-only` only for diagnostics |
| line-rate spurs / per-line DC steps on the sine | analog voltage clamp | `--voltage-clamp off` (§4.2), then AFE 0x01 bits, then §4.3 |
| `frame DC` drifts with the clamp off | the input relaxes to its resting point (τ ≈ 25–30 s, §4.5) | `--recenter` (§4.4), `--current-clamp on`, or the §4.3 bias network |

## 7. Next steps

Done in the 2026-11-19 sessions: doc 09 filled in; route E made gapless (`--full-frame`) and large (`--fake-hz`, up
to 2048×2048); clamp behaviour and usable swing measured (§4.5); `--recenter` wired into `map-alias lock`; audio
line-in (`--audio`); WAV/label export (`tools/raw2wav.py`).

1. **Range:** set offset A ≈ 0x11E (ADC floor at code 0) and find the ADC top (Q32); then decide the default offsets.
2. **Real RF:** capture VHS RF on Y and Pb with the clamp off, check the resting level and Y's bottom clamp with MHz
   content (Q33), crosstalk between the jacks (Q36), and whether vhs-decode is happy with ≈ 8.8 bits (Q39).
3. **Make the clamp-off recipe the default** for `map-alias lock` if step 2 confirms it, with 1408×2048 at 40.000 MSPS
   as the default geometry.
4. **Streaming capture:** replace whole-frame files by a ring-buffered writer that emits per-channel `.s16` (and
   optionally FLAC) directly, with the continuity check running live. Expose the capture core as a library crate.
5. **Per-ADC mux codes** (Q34), so any jack can go to any ADC.
6. **Optional, more range:** VBI-timed re-centring (§4.4, timing measured in §4.5) or the bias network (§4.3, Q35).
7. **Where Pb/Pr lose their LSB** (Q38); the 12-bit experiment (doc 11 §13) only after that and Q34.

### Open questions added by this stage (also in doc 09)

| # | Question | Test |
|---|---|---|
| Q25 | Does the CP analog voltage clamp distort a sync-less signal (sine/RF)? Does IO 0x30 bit 7 (ADV7604 `VOLTAGE_CLAMP_EN`) switch it off on the ADV7842, and is the DC level then stable (floating vs. biased input)? | Phase 3 + §4.2/§4.3 |
| Q26 | Are the hidden KS properties reachable from a non-elevated user-mode process, on our own filter handle opened in parallel to the SDK's? | Phase 0 |
| Q27 | Which RG10 field (bits 0–9 / 10–19 / 20–29) carries ADC0/1/2, and which channel does Y16 carry with RGB input? | one signal on one jack at a time |
| Q28 | Does the host keep up with ~116 explicit-slot reads/s at 720×480, and how many framestore slots are there? | `frames.csv` `read_us`, `framestore: N slots` |
