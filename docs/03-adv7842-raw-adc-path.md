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

## 4. The recipe used

The register set that works on the card (graphics mode, free-run, DPP bypass, CSC pass-through, real samples during
blanking, AA filters off, manual gain 1.0, CP offsets, analog clamp switch) is listed in doc 12 §3 and implemented in
`mwadc/src/adv7842.rs`. Points that differ from the datasheet reading:

- The digital fine clamp (CP 0x6C–0x70) is irrelevant; the **analog voltage clamp** decides, switched by IO 0x30 bit 7
  (undocumented on the ADV7842, `VOLTAGE_CLAMP_EN` on the ADV7604). Its behaviour per channel is in doc 13.
- The CP offsets (0x77–0x7A) only latch when written as one 4-byte block.
- Free-run delivers live ADC samples (`CP_DEF_COL_AUTO = 0`); nothing replaces them.
- All 12 bits per channel reach the FPGA on the 36-bit bus; the stock firmware keeps 10 (doc 11 §5). Getting all 12
  would need a custom FPGA bitstream.

The SDP (composite decoder) has a free-run bit too (`SDP_FORCE_FREE_RUN`, SDP 0xDD[0]), but its output is always
decoded 4:2:2: no raw tap.
