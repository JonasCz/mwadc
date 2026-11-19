# Blackmagic Desktop Video 10.11.4a9 — driver disassembly notes (UltraStudio Express, analog)

Scope: answer, from the shipped Linux driver, (1) which chipset Blackmagic uses for
analog video on the **UltraStudio Express**, (2) whether a **raw ADC mode** is technically
possible, (3) why analog capture from **poor sources (VHS)** is unstable/low quality.

> Status: all register semantics below are **verified** against the ADV7403 Rev B manual
> and ADI's own per-standard settings script (both in this folder, see §7). Remaining
> [INFERENCE] items are marked.

## 1. What was disassembled

| Artifact | Contents |
|---|---|
| `Blackmagic_Desktop_Video_Linux_10.11.4.tar.gz` → `other/x86_64/desktopvideo-10.11.4a9-x86_64.tar.gz` | full driver tree |
| `usr/src/blackmagic-10.11.4a9/bmd-support.a` | **legacy** driver backend (`blackmagic.ko`): ELF64 REL, x86-64, *unstripped*, full C++ symbols. 2.2 MB |
| `usr/src/blackmagic-io-10.11.4a9/blackmagic.a` | **modern** driver (`blackmagic-io.ko`) backend: unstripped, handles 0xa12d+ devices |
| `usr/src/**/{blackmagic_core.c, blackmagic_lib.c, bm*.c}` | open wrappers: PCI probe, DMA, locks, audio glue |

Tooling: Ghidra 12.2.2 headless on the OrbStack `re` machine (project `~/work/bm/ghidraproj`,
program `bmproj`); full decompiler dumps of both objects in `~/work/bm/decomp/legacy/`
(1706 funcs) and `~/work/bm/decomp/modern/` (2645 funcs). Register semantics from
`ADV7403_Manual_RevB.pdf` + `8831.ADV7403_Eval_Board_Docs/ADV7403_ADV7403@_ADV7341-VER.1.3.txt`
(ADI's recommended-settings script, processed to `~/work/bm/adv7403_manual.txt`).

## 2. Where the Express lives in the driver

- PCI ID **0xbdbd:0xa127** (`blackmagic_core.c` probe table) → the *legacy* driver.
- Name string `"UltraStudio Express"` at `.rodata.str1.1+0x92b`, referenced from
  `gBlackmagicDeviceTable` (`.rodata+0x7c00`, 24-byte entries `{u16 device_id, u8 index, …, name}`).
- `BMDCreateHWAbstraction()` (`0x146fab`) maps every table device to
  **`HardwareAbstractionDeckLinkHDExtremeClass`**. Express = table index `0x3b`.
- Thunderbolt is plain PCIe here (`HardwareAbstractionDeckLinkExtremeExpressBridgeClass`,
  `DaisyCutter*` DMA classes).

## 3. Q1 — the analog chipset: ADI ADV740x (ADV7401/ADV7403 family)

One **Analog Devices ADV740x multiformat SDTV/HDTV decoder + RGB graphics digitizer** drives
the analog inputs, at I²C write address **0x40** (7-bit 0x20) — the ALSB=0 strap option of the
ADV7403/ADV7401 (manual Table 70: ALSB=0 → control-port write 0x40, ALSB=1 → 0x42; ADI's eval
board uses 0x42, hence the "42 xx yy" lines in their script). Bit-banged by
`HardwareAbstractionDeckLinkHDProClass::i2c_write (addr<<1 → 7-bit semantics)`.

Verification: every one of the driver's 150+ decoder writes decodes cleanly in the ADV7403
manual's register set (main user map + `SUB_USR_EN` sub map at `0x0E[7]` + CP registers), and
the whole init is a near-verbatim copy of ADI's 2007 eval-board scripts (see §5). This is not
an ADV7842/ADV7442 (no twelve-map layout) nor an SD-only ADV718x (BMD writes CP/HD registers
`0x87/0x88` = `PLL_DIV_MAN_EN`+`PLL_DIV_RATIO[11:0]`, `0x6B` = CP output select, which those
parts don't have at these offsets).

**ADV7401 vs ADV7403 cannot be distinguished from software** — identical register maps
(both documented in the "ADV7401-3" eval-note). On hardware, reading IDENT (`0x11`) or a
board photo would settle it. [INFERENCE: ADV7403 — the Express (2012-13) needs the 12-bit
140 MHz part; BMD's HD analog spec and quality claims are consistent with it.]

Second I²C device `0x69` (write 0xD2) is audio-only (`configureAudioPLL`, 56 writes) — a
programmable clock PLL, not video.

## 4. Q2 — raw ADC mode: technically possible

**Chip level — yes, and BMD itself proves the mechanism works:** the CP (component
processor) is a 3-channel digitizer, and in every component mode BMD runs it with
`PLL_DIV_MAN_EN=1` and a **manually programmed sample-clock divider per display mode** —
the exact pixel-clock ratios per standard (`0x87/0x88`):

| Mode case | PLL_DIV_RATIO | Standard (htotal) |
|---|---|---|
| 4,5 | 0x898 = 2200 | 1080i/59.94 |
| 6 | 0xA50 = 2640 | 1080i/50 (or 1080p/25) |
| 7,8 | 0xABE = 2750 | 1080p/23.98–30 |
| 9,10 | 0x672 = 1650 | 720p/59.94 |
| 0xb | 0x7BC = 1980 | 720p/50 |

plus free-run (`FR_LL` at `0x8F[2:0]`+`0x90`, threshold `CP_F_RUN_TH` at `0xB3`) — the same
free-running-CP recipe as the repo's `docs/03-adv7842-raw-adc-path.md`. The AFE has manual
ADC muxing (`0xC3/0xC4` — BMD writes `0x46/0xB5`, same as ADI's YPrPb script), manual
clamp/gain/offset (CP clamp/AGC/offset sub-map registers), and 4 ADCs at up to 140 MHz.

**Limits:** the ADV740x pixel port is **10-bit per channel** (manual Table 59: 30-bit 4:4:4 =
Cr[9:0]/Y[9:0]/Cb[9:0]); the 7403's 12-bit NSV ADC resolution is truncated at the port — so a
raw mode here is 10-bit, like the Magewell's stock-firmware route. BMD itself always runs
20-bit 4:2:2 @ LLC2 (`0x03=0x84` in SD: OF_SEL=0001 + VBI_EN; `0x6B=0xC1` in CP: 20-bit 4:2:2),
so the stock FPGA firmware expects that; switching the CP to 30-bit 4:4:4 free-run raw output
would need either FPGA cooperation (stock firmware won't parse it) or the same
frame-slot/sync-donor tricks as the Magewell doc 11.

**System level — the driver exposes the same two doors as the Magewell project:**
- `UserClientClass::readFPGARegisterAction` / `writeFPGARegisterAction`
  (`0x13ea80/0x13eab8`): generic 32-bit read/write of **any BAR offset from userspace**.
- `UserClientClass::programEEPROM*` + `DeckLinkFirmwareDownloadSupport{StandardSPI,DoubleSPI,
  MultiSPI,Bitstream}` + `HelperS25flx*`: **userspace firmware-flash write/verify** for the
  FPGAs → a custom-bitstream route (doc-08 style) exists without hardware modification.

## 5. Q3 — VHS quality: BMD runs ADI's 2007 eval-board script, minus the parts that help

`HardwareAbstractionDeckLinkHDExtremeClass::HardwareConfigureVideoInput` writes, per input
mode, a copy of ADI's recommended settings. Composite (CVBS) init, verbatim from the driver:

```
0x0F=0x80 (chip reset) + 50 ms
0x00=0x05  CVBS input select (board wiring: AIN5; ADI eval uses AIN10)
0x03=0x84  OF_SEL=0001 (20-bit 4:2:2 @ LLC2) + VBI_EN
0x04=0x50  ext. output control
0x8F=0x50  LLC pad select (SD)
0x0F=0x40  release reset
0x17=0x41  Y-shaping filter: auto narrow-notch for poor sources, wideband+comb for good
0x31=0x02  clear NEWAV_MODE
0x3A=0x17  latch clock, power down ADC1/2/3
0x3B=0x80  external bias
0x3D=0xA2  manual window enable, colour-kill threshold = 2
0x3E=0x64, 0x3F=0xE4   (bias windows; ADI uses 0x6A/0xA0)
0xF9=0x03  VS-coast: extended V lock range
0x0E=0x80 → sub map: 0x81=0x30, 0xB1=0xFF, 0xB6=0x08, 0xC0=0x9A, 0xCF=0x50,
               0xD0=0x4E, 0xD6=0xDD, 0xD7=0xE2 → 0x0E=0x00
0xE5=0x51
```
S-video is the same with `0x00=0x06/0x15/0x16`, `0x3A=0x13/0x14`; component adds the CP
block of §4.

Diff against ADI's own SD CVBS script — **what BMD omits or changes**:

| Reg | ADI script | BMD | Effect (VHS-relevant) |
|---|---|---|---|
| **`0xF3` AA_FILT_EN** | `01` CVBS / `03` YC / `07` YPrPb | **never written** | **On-chip anti-alias filters stay disabled (reset = 0).** ADI enables them in every mode; they are "designed for SD video, ~6 MHz, most effective at 54 MHz sampling" — exactly the SDP's 4× oversampled path BMD uses. Without them, out-of-band VHS junk/noise aliases into the video band. Confirmed, not speculation. |
| **`0x86` STDI line-count mode** | `0x0B` | **never written** | Standard-detection stays in the default (sync-count) mode; ADI's setting improves detection/locking stability on nonstandard sources. |
| **`0x1D` EN28XTAL** | `0x47` (28.63636 MHz crystal) | **never written** | Chip runs in default 27 MHz crystal mode → subcarrier digitally synthesized rather than 8×FSC-locked. |
| sub-map `0x52/0x54/0x7F/0x90–0x94/0xD1` | written (SOY/SOG clamp filter, CML level, CP AGC conditioning) | **skipped** | The CP front-end conditioning ADI applies is left at reset values. |
| `0x3E/0x3F` | `0x6A/0xA0` | `0x64/0xE4` | Bias/level-measurement windows differ from ADI's. |
| `0x17` Y-shaping | `0x41` | `0x41` | *Same* — auto narrow-notch for poor sources; this one BMD copied (it is sane for VHS). |
| `0xF9` VS-coast | `0x03` | `0x03` | Same (good). |
| `0x3D` colour-kill | `0xA2` | `0xA2` | Same (threshold 2). |
| `0x38/0x39/0x19` comb | default | **never written** | Chroma comb left at defaults: adaptive 5↔3-line NTSC / PAL comb, wide split filter. On color-under VHS (line-to-line phase errors) a comb is the wrong filter → dot crawl and luma/chroma cross-leak; the chip's manual override is never used. |
| `0x2C` AGC | default `0xAE` | `0xAE` when AGC on, `0x8C`+manual gains when off | Sync-tip luma AGC + chroma AGC **on by default** (`Init` stores `+0x314=1`). The only user control is a hidden on/off bool (`SetAnalogueVideoInputAGCEnabledEb`, not in the public SDK); no AGC speed/threshold/peak-white tuning exists anywhere in the driver. AGC on a noisy VHS sync tip = level pumping. |
| gain API | — | −100…100 deltas → 12-bit `CMG/LMG` manual gains, time constants forced `11` | Coarse, no per-condition trim. |

**Bottom line:** the Express's decoder is programmed with ADI's reference init *minus*
precisely the poor-source provisions — anti-alias filters (off), STDI line-count mode (off),
comb/split-filter overrides (defaults), CP clamp/AGC conditioning (skipped), AGC permanently
in sync-tip auto mode with only a hidden kill-switch. Your hypothesis is confirmed by the
register values: the ADV part has the features, the driver never enables them. The
reputation for instability is consistent with re-running this fixed table (full chip reset +
relock) on every input/format change, with no per-source adaptation.

## 6. Open items

- ADV7401 vs ADV7403 on the physical Express board: needs `IDENT` (`0x11`) readback on
  hardware or a board photo. No further datasheets needed for the analysis itself.
- The `0x69` audio-PLL part identity (not video-relevant).

## 7. Sources

- Blackmagic Desktop Video Linux 10.11.4a9 driver objects (this folder).
- `ADV7403_Manual_RevB.pdf` — ADV7403 Rev B datasheet manual (register definitions).
- `8831.ADV7403_Eval_Board_Docs/ADV7403_ADV7403@_ADV7341-VER.1.3.txt` — ADI
  recommended-settings script (per-standard register init, annotated).
- `Nonstandard_Video_Formats_17_Sept_08.pdf` — ADI app note on nonstandard-video decoding.
- Cross-refs: `vendor/UG-206.pdf` (ADV7842 maps), ADV7184/ADV7401 datasheets.

## 8. Key symbols (legacy object)

| Symbol | Addr | Role |
|---|---|---|
| `BMDCreateHWAbstractiontPhPvPb` | 0x146fab | device → abstraction class factory |
| `gBlackmagicDeviceTable` | 0x7c00 (.rodata) | 24-byte device records + names |
| `HardwareAbstractionDeckLinkHDExtremeClass::HardwareConfigureVideoInputEjjj` | 0x122cd6 | **the** analog decoder init |
| `…HDExtremeClass::analogueVideoInputLevelsChangedEv` | 0x128a58 | gain/AGC updates |
| `…HDExtremeClass::EnableAnalogueVideoInputAntialiasFilterEb` | 0x124778 | AA toggle (FPGA BAR bit, mask 0xff00ffff — *not* the ADV740x `0xF3` AFE filters) |
| `…HDExtremeClass::SetAnalogueVideoInputAGCEnabledEb` | 0x1247ca | hidden AGC bool (default 1) |
| `…HDProClass::i2c_write/readEiii` | 0x12b52a/0x12b4f0 | bit-bang I²C, 7-bit addr ×2 |
| `…HDExtremeClass::configureAudioPLLEv` | 0x127e18 | audio PLL @ I²C 0x69 |
| `UserClientClass::read/writeFPGARegisterAction` | 0x13ea80/0x13eab8 | userspace BAR r/w |
| `UserClientClass::programEEPROM…` | 0x13eb4c+ | userspace flash write |
