# 14 — VHS / poor-source handling: Magewell stock driver vs Blackmagic

Question: for **standard capture with the manufacturer's own driver and firmware** (CVBS / S-video through
the ADV7842 SDP — *not* the raw-ADC project of docs 03/11), what settings does the Magewell driver actually
program, and how does that compare to what Blackmagic did on the UltraStudio Express
(`usb-tb-blackmagic/blackmagic-driver-analysis.md` §5), whose VHS reputation is poor?

Sources:

- `ProCaptureLib_64.lib` 1.3.4458 (Ghidra decompile: `vendor/ProCaptureLib_64-1.3.4458_ghidra-12.2_decompiled.c`);
  init table `g_regItemsInit` dumped from the ELF `.rodata` at 0x2a80 — 75 byte-triples `{map 8-bit, reg, val}`,
  loop at decompile L9237–9246.
- ADI **UG-214** (ADV7842 hardware manual), **UG-206** (register maps **with reset defaults**, §1.4 AFE / §1.5 SDP /
  §1.8 SDP_IO), **ADV7842 Register Settings Recommendations Rev 1.8** (ADI's per-standard script, the analogue of
  the ADV7403 script used in the Blackmagic analysis), mainline `vendor/adv7842.c`.
  Text extracts + dumps on the OrbStack `re` machine, `~/work/mw-vhs/` (UG-214.txt, UG-206.txt, adv7842_rec.txt).
- Register semantics verified against UG-214/UG-206; reset defaults from UG-206 DEF columns. [INFERENCE] marked.

## 1. Chip generation (why the comparison is not apples-to-apples)

| | Blackmagic UltraStudio Express (2012) | Magewell Pro Capture (2014+) |
|---|---|---|
| Decoder | ADI **ADV740x** (10-bit, 140 MHz ADCs) at I²C 0x40 | ADI **ADV7842** (4× 12-bit, 170 MHz ADCs) at IO 0x40, SDP 0x90, SDP_IO 0x94, AFE 0x4C |
| SD core | 2-D adaptive comb only | **3-D comb** (frame-store based) + 2-D fallback, frame/line **TBC**, VCR-type signal detection, noisy/very-noisy input classification, head-switch detection, Macrovision detect, 7-standard autodetect |

The ADV7842 SDP is a generation newer and carries the poor-source provisions the ADV740x lacks entirely
(VCR detection with a dedicated gain path, HQI/LQI auto shaping driven by measured nonstandardness,
TBC). The interesting questions are what the driver *enables* of that, and what it leaves broken.

## 2. Every ADV7842 write the Magewell lib makes for CVBS / S-video (verified)

### 2.1 Init table `g_regItemsInit` (once, at front-end create)

Contains **no SDP/SDP_IO writes at all** — IO/HDMI/CP/AFE/REPEATER only. Rows relevant to analog:
`AFE 0x0C=0x1F`, `AFE 0x12=0x63` (both "ADC range improvement", ADI rec), `AFE 0xB5=0x01`,
`IO 0x01=0x86` (PRIM_MODE=6 HDMI + `ADC_HDMI_SIMULT_MODE`), `IO 0x03=0x42` (36-bit 4:4:4), `IO 0x05=0x28`
(`DATA_BLANK_EN`), `IO 0x19=0x83` (LLC DLL), `IO 0xF1–0xFE` = the I²C map-address assignments, plus
`AFE 0x16 = <computed sync-slice level>` after the loop (private ioctl `SET_VIDEO_SYNC_SLICE_LEVEL`, 0x4004500A).

### 2.2 `_SetInputType` case 0x10/0x20 — on every switch to CVBS or Y/C (decompile L7322–7377)

| Write | Register (UG-214/206) | Reset DEF | Meaning |
|---|---|---|---|
| IO 0xFF = 0x08 | `SDP_RESET` (0xFF[3], self-clearing) | — | pulse-reset the SDP block on input switch |
| IO 0x00 = 0x01 (CVBS) / 0x09 (Y/C) | `VID_STD` (0x00[5:0]) | 0x08 | PRIM_MODE=0 (SDP): **SD 4×1 CVBS** / **SD 4×1 YC** — 4× oversampled SDP path |
| IO 0x01 = 0x80 | `PRIM_MODE` = 0 (SDP) | — | route to SDP |
| SDP 0x12 = 0x00 | `SDP_3D_COMB_EN`(0) [DEF 0x01], `SDP_FR_TBC_EN`(2), `SDP_SHIP_EN`(3) | 0x01 | **3-D comb explicitly disabled** (reset default is ON); frame TBC off |
| SDP_IO 0x39 \|= 0x40 | *undocumented in UG-206/UG-214 and ADI's rec list* | — | read-modify-write, bit 6 set — ADI-silicon housekeeping, function unknown |
| SDP 0x0E = 0x21 | `SDP_SCM_CTI_EN`(5)=1, `SDP_Y_2D_PK_EN`(4)=**0** [DEF 1], `SDP_CTI_EN`(0)=**1** [DEF 0] | 0x31 | disables luma 2-D peaking (exactly ADI's rec for *2-D-comb-only mode*, rec doc §3.2.1) and **enables chroma transient improvement** |
| AFE 0x01 = 0x06 | AFE power-down control (undocumented layout, ADI-listed) | — | powers down unused AFE slices |
| AFE 0x00 = 0x0E (CVBS) / 0x0A (Y/C) | `PDN_ADC1/2/3` | 0x0F | CVBS: only ADC0 up; Y/C: ADC0 (Y) + ADC2 (C) |
| AFE 0x02 = 0x80 / 0x86; 0x03 = 0xB0 / 0xA0; 0x04 = 0xC0 | `ADC_SWITCH_MAN`, `ADCx_SW_MAN` | 0x00 | manual mux: CVBS→Ain11→ADC0; Y→Ain10→ADC0, C→Ain12→ADC2 |
| SDP_IO 0x29 = 0x10 | `SDP_TRI_MEMORY_IF` (0x29[4]) | 0x00 | tri-state the SDP **SDRAM interface** (UG-214: "setting this bit tristates the interface…") — **no external frame memory is fitted** on the card |
| SDP_IO 0x97 = 0x00 | `SDP_HS_WIDTH[7:0]` | 0x20 | ADI rec "Hsync width Adjustment" (rec doc §3.1.1) |
| SDP_IO 0xB2 = 0x60 | clears `SDP_SAV_EN`/`SDP_EAV_EN` (0xB2[3:2], DEF 0x6C) | 0x6C | "Disable AV codes" (ADI rec; same write as mainline adv7842.c L1828) |
| SDP 0x00 = 0x7F | `SDP_AD_{PAL,NTSC,PALM,PALCN,PAL60,N443,SECAM}_EN` | 0x02 (NTSC only) | autodetect **all 7 standards** incl. SECAM — ADI rec is 0x3F (PAL/NTSC family, *no* SECAM) |
| SDP 0x01 = 0x00 | `SDP_*_PED_EN` (pedestal) | 0x36 | all pedestals off (ADI rec; removes NTSC 7.5-IRE setup) |
| SDP 0x03–0x06 = E4/0B/C3/FE | `SDP_Y_AGC_EN`=1, `SDP_PW_EN`=1, **`SDP_MAN_GAIN_VCR`=1** [DEF 0], `SDP_Y_GAIN_MAN`=0x40B; `SDP_C_AGC_EN`=1, `SDP_PC_EN`=1, `SDP_C_GAIN_ACT_MAN`=0x3FE | 0xC4/0x0B/0xC3/0xC0 | sync-tip luma AGC + burst chroma AGC + peak-white/peak-chroma limiters on; **when the SDP detects a VCR-type input it switches to the manual gains** — values are *verbatim* ADI's "Gain Settings for VCR Type Signals" (rec doc §3.2.5) |
| SDP 0xA7 = 0x00 | coring control (ADI rec, undocumented detail) | 0x00 | ADI recommended write |
| IO 0x53 = 0x01 | TTXT/VITC/CCAP available interrupt-clear (self-clearing) | 0x00 | housekeeping |

### 2.3 Runtime, `_DetectSignalStatus` cases 0x10/0x20 (every 50–100 ms, decompile L8396–8561)

Reads (poll loop):

- SDP 0x5A[0] `SDP_VIDEO_DETECTED`: not set → state 0 (`MWCAP_VIDEO_SIGNAL_NONE`); set → state 1
  (`UNSUPPORTED`); then SDP 0x56[0] `SDP_FREE_RUN`: not free-running → state 3 **LOCKED**. There is no
  LOCKING state on the SDP path: a signal that is detected but makes the SDP fall back to free-run
  (reset default 0xDD = 0xBC, `SDP_FREE_RUN_AUTO=1`) is reported "detected but cannot lock" and the lib
  substitutes the status image instead of capture — for marginal VHS that *is* the failure mode.
- SDP 0x52[3:0] `SDP_STD` (UG-214 §7.4.1) → internal decode-standard code for the SDK status:
  0=NTSC-M/J, 2=NTSC-443, 3=60 Hz SECAM, 4=PAL-M, 6=PAL-60, 0xC=PAL-CombN, 0xE=PAL-B/G/H/I/D, 0xF=SECAM.
- SDP 0x59[3] `SDP_AD_50_60_HZ` → selects the 525/60 vs 625/50 timing template
  (frame duration 33.36 ms / 40 ms, htotal 858/864, lines 525/625 in the code constants).

Writes, **only when the detected standard changed** (no SDP reset, no relock):

| Reg | NTSC branch | PAL branch | Meaning |
|---|---|---|---|
| SDP 0x03 | 0xE4 | 0xE3 | `SDP_MAN_GAIN_VCR`=1; luma gain high bits |
| SDP 0x04 | 0x0B (gain 0x40B = 1.011×) | 0xE8 (0x3E8 = 0.977×) | manual VCR luma gain |
| SDP 0x05 | 0xC3 | 0xC4 | chroma gain high bits |
| SDP 0x06 | 0xFE (0x3FE) | 0x11 (0x411) | manual VCR chroma gain |
| SDP_IO 0xAA | 0x04 (reset default) | 0x05 | V-sync vertical end adjust |
| SDP_IO 0xB0 | 0xC0 (reset default) | 0xCC | half-line timing adj. — PAL value is ADI's CEA-861 rec (§3.2.4) |

PAL and NTSC VCR-gain blocks are byte-identical to ADI rec doc §3.2.5 (incl. ADI's own internal
comment inconsistency: their PAL comment says 0x4DC, the register split encodes 0x411).

### 2.4 Never written by the lib (reset defaults retained) — verified against the full decompile

SDP 0x07/0x08 **colour kill**: `SDP_CKILL_EN`=1, low/high thresholds 0x0B/0x1A (DEF 0x8B/0x1A) — on.
SDP 0x19/0x1A/0x1B **Y shaping**: `SDP_Y_SHAPE_AUTO_EN`=1 (DEF 0xCD), HQI filter 0x0D, LQI 0x15, SCM 0x1E —
automatic HQI↔LQI switching on noisy / nonstandard / VCR-type inputs.
SDP 0x1C–0x1E chroma shaping auto (DEF 0xC4…), 0x1F comb split filter (DEF 0x12), 0x20 C-IF filter.
SDP 0x0A/0x0B gain-loop speeds (DEF 0xE5 = 5/6), 0x0C/0x0D digital/analog clamp speeds (DEF 0xE5/0xE4).
SDP 0x34 **line TBC**: `SDP_TBC_EN`=1 at reset (DEF 0xA0), never touched.
SDP 0x7B VS-coast parameters (DEF 0x69: `SDP_EXTEND_VS_MAX_FREQ`=1, `MIN_FREQ`=0).
SDP 0x89 gain limiters off (DEF 0x03), 0x98/0x99/0x9A detection/shaping deglitch filters (DEF 0xBF/0x10/0x01,
3-D-comb decision deglitch 0.25 s), 0xA1/0xA2 noisy/very-noisy thresholds (DEF 0x50/0xA0),
0xA3–0xAA 3-D-comb interlocks and sensitivity (DEFs), 0xDD free-run (DEF 0xBC, auto), 0x13–0x17 proc amps
(SDK contrast/brightness/saturation are applied in the FPGA colour matrix instead, doc 06 §3).
AFE 0x05 **anti-alias filters**: DEF 0x00 → **off**, never enabled.
CP free-run/clamp/CSC registers (doc 11 §3 list) — untouched in SDP mode.

## 3. Comparison vs Blackmagic's UltraStudio Express (ADV740x)

BMD column from `usb-tb-blackmagic/blackmagic-driver-analysis.md` §5 (driver 10.11.4a9); Magewell column from §2 above.

| Poor-source provision | Blackmagic (ADV740x) | Magewell (ADV7842) |
|---|---|---|
| **Comb filter** | 2-D adaptive comb, defaults, override never used → dot crawl / cross-leak on colour-under VHS | 2-D comb **only**: 3-D comb reset-ON but explicitly disabled (SDP 0x12=0x00) because the board has **no SDRAM at the ADV7842** (memory IF tri-stated, 0x29[4]). Same fundamental 2-D limitation, though imposed by hardware, not skipped in software |
| **Time base correction** | none in the ADV740x SDP path used | frame TBC off (needs the absent SDRAM); **line TBC left at reset default ON** (SDP 0x34=0xA0, never written) — [INFERENCE] whether it functions without external memory is untested; UG-214's frame-sync block diagram routes TBC through the external frame memories |
| **AGC** | sync-tip AGC permanently on, only a hidden on/off bool, no VCR mode, no speed/threshold tuning → level pumping on noisy sync tips | sync-tip luma AGC + burst chroma AGC + peak-white/peak-chroma recovers, loop speeds at default; **VCR-type input detected on-chip → switches to fixed manual gains** (ADI's recommended VCR values) — no pumping on VHS sync |
| **Y shaping for poor sources** | 0x17=0x41 auto narrow-notch (the one ADI provision BMD copied) | auto HQI↔LQI at reset defaults, driven by measured conditions (noisy/very-noisy input, head-switch, line-count/block/frame nonstandardness) — richer version of the same idea |
| **Colour kill** | 0x3D=0xA2 (manual window enable, threshold 2) | ADI defaults: enable + thresholds 0x0B/0x1A |
| **Anti-alias filters** | **omitted** — ADI's script enables them (0xF3), BMD never writes (reset = off) → VHS junk aliases into band | **also off** (AFE 0x05 reset 0x00, never written) — but ADI's own ADV7842 recommended-settings script doesn't ask for them either; same aliasing exposure [INFERENCE: measurable on hardware] |
| **Detection robustness** | STDI line-count mode (0x86) skipped, EN28XTAL skipped | full 7-standard autodetect (0x7F — **more than ADI's rec 0x3F**: adds SECAM; slight mis-detection risk on marginal signals [INFERENCE]); nonstandardness monitors (line/block/frame/head-switch) feed shaping and status |
| **VS coast / lock range** | 0xF9=0x03 extended V-lock (copied from ADI) | reset default 0x69 (max-freq extension on, min-freq off), never tuned |
| **Behaviour on change** | **full chip reset + 50 ms + relock on every input/format change** — fixed table, no adaptation | SDP_RESET pulse only on *input-type* switch; **detected-standard change (NTSC↔PAL/SECAM…) is handled by updating 6 registers in-place, no reset, no relock**; free-run auto gives stable timing through loss |
| **Reference clock** | 27 MHz mode (EN28XTAL skipped) → synthesized subcarrier | 28.63636 MHz crystal fitted at the ADV7842 (doc 02) — the part's native FSC-locked clocking |

## 4. Findings

1. **Magewell runs the ADI-recommended SDP configuration almost verbatim.** Of every VHS-relevant
   register it writes, the only deviations from ADI's own script/defaults are: autodetect 0x7F vs 0x3F
   (adds SECAM), CTI enabled (0x0E[0] 0→1), and the board-forced 0x12=0x00 / 0x29[4] (no frame store).
   Blackmagic's init, by contrast, was ADI's script *minus* the poor-source provisions (AA filters,
   STDI line-count mode, CP conditioning).
2. **The ADV7842's unique weapons — 3-D comb and frame TBC — are dead on this card by board design**
   (no SDRAM on the decoder). Magewell disables the 3-D comb deterministically (reset default is ON,
   which would otherwise hang off absent memory). What survives is: 2-D comb + line TBC + VCR gain
   handling + HQI/LQI shaping. So Magewell ≈ "best possible 2-D-comb SDP configuration"; Blackmagic ≈
   "reference init minus the hard bits".
3. **Magewell adapts at runtime, Blackmagic re-ran a fixed table.** Standard changes are absorbed with
   six in-place register writes; BMD's driver power-cycles the whole decoder per change.
4. **Same anti-alias omission on both** — the one provision ADI's ADV7842 script also doesn't request.
   For 4×-oversampled SD decoding the AFE AA filters are the first line of defence against VHS
   out-of-band junk; on the Magewell they are available (AFE 0x05, programmable 10–146 MHz bands) but off.
   Enabling them is a one-I²C-write experiment for poor sources (doc 03 §2).
5. **User-visible controls**: the SDK exposes contrast/brightness/saturation/hue (FPGA matrix), not the
   decoder's own conditioning; there is no exposed AGC/VCR-gain/colour-kill/comb control — but unlike
   BMD (hidden AGC bool only), the private I²C ioctl (doc 11 §9) lets you reach every SDP register without
   touching the driver.

## 5. Open items

- SDP_IO 0x39 bit 6: set by Magewell on every SDP entry, documented nowhere (UG-214, UG-206, ADI rec doc,
  mainline driver all silent). Function unknown — candidate for hardware readback experiments.
- Does line TBC (SDP 0x34[7], default ON) actually correct without external SDRAM? Readback + jitter
  measurement on a VCR source would settle it. If inert, VHS timebase error passes to the FPGA as
  pixel-clock jitter — visible as wobble that a 3-D-comb part with memory would have absorbed.
- Windows driver (`MWProCapture.sys` 4323, older than the Linux 4458 lib) not re-audited for this table;
  the Linux lib is the canonical reference here.
- Effective chroma gain for the PAL VCR block is 0x411 per the register split (ADI's comment says 0x4DC) —
  ADI doc bug, kept as-is by Magewell.

## 6. Key locations

| Item | Where |
|---|---|
| init table loop | `vendor/ProCaptureLib_64-1.3.4458_ghidra-12.2_decompiled.c` L9230–9249; bytes at ELF `.rodata` 0x2a80 (`nm: g_regItemsInit`) |
| CVBS/YC input setup | same file, `_SetInputType` L7213–7380 (cases 0x10/0x20) |
| SDP status poll + per-standard rewrite | same file, L8396–8561 |
| AFE/SDP/SDP_IO defaults | UG-206 §1.4/§1.5/§1.8 (DEF columns) |
| ADI per-standard script | `vendor/ADV7842_Recommended_Settings_Rev1.8_17th_November_2010.pdf` §3 (extract: re:`~/work/mw-vhs/adv7842_rec.txt`) |
| Blackmagic counterpart | `usb-tb-blackmagic/blackmagic-driver-analysis.md` §5 |
