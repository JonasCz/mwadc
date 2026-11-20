# 03 — ADV7842 as a free-running raw ADC

Sources: ADV7842 datasheet Rev. B (short), ADI **UG-214** Hardware User Guide Rev. 0 (full register map), Linux
`drivers/media/i2c/adv7842.c` (mainline). Register notation `NAME, Addr <8-bit map addr> (<block>), 0xRR[bits]`
as in UG-214.

## 1. Why the CP (component processor) path and not the SDP

| Path | What it does | Raw output? |
|---|---|---|
| **SDP** (standard definition processor) | CVBS / S-video decoder: 8× oversampled ADC → comb filter, chroma demod, decimation to 4:2:2 at 27 MHz LLC | **No.** No bypass register exists (checked UG-214 SDP map). Only VBI lines can be passed "unfiltered", still decimated to 13.5 MHz luma. |
| **CP** (component processor) | Component/graphics digitizer: three ADCs → clamp → gain → optional decimation (DPP) → CSC → 4:4:4 36-bit output on P[35:0] at the pixel clock | **Effectively yes** in 1×1 (non-decimated) graphics mode with `DPP_BYPASS_EN=1`, manual clamp/gain, CSC off: three synchronous 12-bit sample streams, one per clock. |

The CP's "graphics" mode is designed to digitize VGA up to UXGA at 170 MHz, i.e. it is a straight 3-channel digitizer.
Nothing in it is specific to video except clamp timing and the DE/HS/VS framing, both of which we control.

## 2. ADC front end facts (datasheet)

- Four 12-bit ADCs, 12.825–170 MHz LLC range. INL/DNL specified at 27/54/74.25 MHz (12-bit) and 170 MHz (9-bit level).
- ADC input range 1.1 V p-p around CML ≈ 0.91 V midscale. Inputs are AC-coupled on the PCB per ADI reference design
  (75 Ω termination, series coupling cap) — expected on the Magewell board too (unverified).
- Programmable anti-alias filters per ADC (`AA_FILTER_ENx`, AFE 0x4C 0x05[3:0]); bandwidth table via
  `AA_FILT_HIGH_BW[1:0]` (<17 / <42 / <92 / <146 MHz pass bands) and `AA_FILT_PROG_BW[1:0]` (fine steps, e.g. 10/12/14 MHz
  in the lowest range). Can be disabled entirely.
- 12-channel input mux. ADI recommended wiring (likely followed by Magewell): RGB graphics → Ain1/2/3, component → Ain4/5/6,
  SCART RGB → Ain7/8/9, SCART CVBS → Ain10, CVBS → Ain11, Y/C → Ain10/12. Manual routing: `ADC_SWITCH_MAN` (AFE 0x02[7]) +
  `ADC0_SW_MAN[3:0]` (AFE 0x03[7:4]: 0001=Ain1, 0100=Ain4, 0111=Ain7, 1001=Ain9, 1010=Ain10, 1011=Ain11), `ADC1_SW_MAN`
  (0x03[3:0]), `ADC2_SW_MAN` (0x04[7:4]), `ADC3_SW_MAN` (0x04[3:0]). Automatic presets: `AIN_SEL[2:0]` (AFE 0x02[2:0]):
  000 = Ain1|Ain2|Ain3, 001 = Ain4|5|6, 010 = Ain7|8|9, 011 = Ain10|11|12, 100 = Ain9|4|5|6.

**Consequence:** any bracket input (VGA R/G/B, component, S-video Y/C, composite) can be routed to ADC0/1/2 and captured
raw via the CP, regardless of what the connector was meant for. The composite jack is just "Ain11".

## 3. Sample clock without any external input: the free-run timing generator

In analog CP mode the pixel clock is synthesized by a PLL from the horizontal sync:

```
F_LLC = PLL_DIV_RATIO × F_HS           (UG-214 Eq. 1)
PLL_DIV_MAN_EN, Addr 40 (IO), 0x16[7]      — 1 = use manual ratio
PLL_DIV_RATIO[12:0], Addr 40 (IO), 0x16[4:0]; 0x17[7:0]   — sequential write of 0x16 then 0x17
```

With no sync present the CP **free-runs**: it generates its own HS/VS from the 28.63636 MHz crystal, with the line length set by

```
CH1_FR_LL[10:0], Addr 44 (CP), 0x8F[2:0]; 0x90[7:0]   — free-run line length in crystal clocks (0 = derive from VID_STD)
CP_FORCE_FREERUN, Addr 44 (CP), 0xBF[0]              — 1 = force free run regardless of input
CP_DEF_COL_AUTO,  Addr 44 (CP), 0xBF[1]              — 0 = do NOT replace output with a default colour while free-running
CP_FREE_RUN,      Addr 44 (CP), 0xFF[4] (RO)         — status
CH1_F_RUN_THR[2:0], Addr 44 (CP), 0xF3[2:0]          — entry/exit thresholds (driver writes 0xF3 = 0xDC)
```

So the effective sample rate is

```
F_LLC = PLL_DIV_RATIO × 28.63636 MHz / CH1_FR_LL
```

The mainline driver does exactly this for arbitrary "custom timings" (`configure_custom_video_timings()` in adv7842.c):
`PLL_DIV_RATIO = htotal`, `CH1_FR_LL = htotal × f_xtal / pixelclock`, `PRIM_MODE=2` (graphics), `VID_STD=0x07`
(auto-graphics), plus the active window registers (CP 0x26–0x29 SAV/EAV, 0xA5–0xA7 VBI, 0xAB/0xAC height).

Worked examples (all internal, nothing connected):

| CH1_FR_LL | free-run HS | PLL_DIV_RATIO | F_LLC |
|---|---|---|---|
| 1820 | 15.734 kHz | 1716 | 27.000 MHz |
| 1024 | 27.965 kHz | 1431 | 40.018 MHz |
| 716 | 39.995 kHz | 1600 | 63.99 MHz |
| 512 | 55.93 kHz | 1788 | 100.0 MHz |

Limits: `CH1_FR_LL` ≤ 2047, `PLL_DIV_RATIO` ≤ 8191, F_LLC 12.8–170 MHz; keep HS in the tens-of-kHz range the PLL expects.
UG-214 notes PLL_DIV_RATIO must be even in oversampling modes (not our case at 1×1).

## 4. Register checklist for raw mode (to be validated on hardware)

IO map (0x40):
- `0x01[3:0] PRIM_MODE = 0010` graphics; `0x00[5:0] VID_STD = 0x07` (auto graphics, as the driver uses).
- `0x16/0x17` PLL_DIV_MAN_EN=1 + ratio (see above).
- Output: `OP_FORMAT_SEL` for 36-bit 4:4:4 SDR (driver default for RGB mode writes IO 0x03 = 0x40-class values; confirm),
  `OP_CH_SEL` channel order, no bit swapping, `TRI_PIX`/`TRI_LLC`/`TRI_SYNCS` = 0 (outputs enabled).
- `0x05[3] DATA_BLANK_EN = 0` — the Magewell init writes IO 0x05 = 0x28 (blanking on); clear bit 3 (→ 0x20) so real
  ADC samples are output during H/V blanking (needed for gapless capture through the stock FPGA, doc 11).
- `0x15` tristate control, `0x19` LLC DLL phase (`LLC_DLL_EN`, `LLC_DLL_PHASE[4:0]`) — only for timing closure at the FPGA.

AFE map (0x4C):
- `ADC_SWITCH_MAN=1`, `ADCx_SW_MAN` route the chosen Ain pins to ADC0/1/2; power ADC3 down (`PDN_ADC3`, `PDN_ADC_CLK3`, 0x00).
- `AA_FILTER_EN0..2`: 0 (off) for maximum bandwidth, or on with the widest useful band for anti-aliasing at low sample rates.

CP map (0x44):
- `CP_FORCE_FREERUN=1`, `CP_DEF_COL_AUTO=0`, `CH1_FR_LL`, `CH1_F_RUN_THR`.
- `DPP_BYPASS_EN, 0xBD[4] = 1` (only effective in non-decimated 1×1 modes — which graphics is).
- Gain: `GAIN_MAN, 0x73[7] = 1`, `A_GAIN[9:0]` (0x73[5:0];0x74[7:4]), `B_GAIN`, `C_GAIN`; `AGC_MODE_MAN`/`AGC_FREEZE` (0x71/0x73) off.
- Clamp: `CLMP_A_MAN, 0x6C[7]=1` + `CLMP_A[11:0]` (0x6C[3:0];0x6D — write in order, no other I2C in between), `CLMP_BC_MAN,
  0x6C[6]` + `CLMP_B`/`CLMP_C` (0x6E–0x70), `CLMP_FREEZE, 0x6C[5]`. `IGNR_CLMP_VS_MAR_*` irrelevant when manual.
- CSC: `MAN_CP_CSC_EN, 0x69[4]` = 1 with identity / or select "no CSC" so A/B/C pass straight through (verify readback
  `CSC_COEFF_SEL_RB`).
- Active window registers (0x26–0x29, 0xA5–0xA7, 0xAB/0xAC) matter only for DE; a custom bitstream ignores DE.

Not needed: HDMI blocks (power down `CP_PWRDN`? no — CP must be up; power down HDMI RX/`XTAL_PDN` carefully, they share
the crystal buffer; see UG-214 §3.x power modes).

## 5. Known caveats / risks (see 09-open-questions.md)

1. **Does the CP really emit live ADC data in forced free-run with `CP_DEF_COL_AUTO=0`?** UG-214 describes free-run as
   "stable clock and predictable data"; the default-colour insertion is a separate, disable-able control, which implies
   the data path stays connected. The v4l2 control `V4L2_CID_ADV_RX_FREE_RUN_COLOR_MANUAL` toggles 0xBF[2]. Must be tested.
2. **Clamping on a signal without blanking.** The analog current clamps and the digital fine clamps are timed to the
   (synthetic) back porch. With a continuous RF input the clamp loop would servo on random signal; use manual clamp values +
   `CLMP_FREEZE`. The analog coarse clamp's behaviour when frozen needs measurement (DC drift / clipping). The RF from a VCR
   head amp is AC-coupled and symmetric, so a midscale bias is what we want.
   **Measured (doc 12 §4.5):** the digital clamp registers are irrelevant; the analog voltage clamp decides. Y/ADC0 gets a
   bottom clamp (trough held ≈ 244 steps above the ADC floor, no artefacts, ≈ 780 steps usable); Pb/Pr get a mid-level clamp
   that disturbs the signal. With the clamp off (IO 0x30 bit 7 = 0) every channel is clean and rests ≈ 22 % up its range
   (≈ 444 steps symmetric swing).
3. **Gain range.** `A_GAIN` etc. are 10-bit digital gains after the ADC; the analog gain is fixed-ish (AGC targets). VCR RF
   tap levels (tens to a few hundred mV p-p) may need the external amplifier the vhs-decode project already uses.
4. **Bits.** All 12 bits per channel appear on P[35:0] in 36-bit mode. (The stock Magewell firmware only DMAs ≤10-bit
   formats; a custom bitstream gets all 12.) Measured on the stock path: RG10 gives Y/ADC0 10 bits; Pb and Pr arrive with
   2× scale and the lowest bit always 0 (9 bits), doc 12 §4.5.
5. **I2C map addresses.** Verified from the Magewell lib's init table: it programs the ADI defaults (CP=0x44, SDP=0x90,
   AFE=0x4C, …), see doc 11 §3, which also lists every register the stock driver writes per input type.

## 6. Alternative: SDP free-run (not useful)

`SDP_FORCE_FREE_RUN, Addr 90 (SDP), 0xDD[0]` exists but the SDP output is always the decoded 4:2:2 stream; no raw tap.
Documented here only so nobody re-investigates it.
