# 15 — Other cards: Pro Capture DVI, Dual DVI, AIO and the "version B" boards

Which Magewell cards mwadc can drive besides the Pro Capture HDMI, from a Ghidra decompile of the Windows driver
`MWProCapture.sys` 1.3.0.4437 (2026-10-12), compared with 1.3.0.4323. None of these cards has been tested: the
results below are what the driver does, plus mwadc's support for it (`core/src/board.rs`).

## 1. Summary

| Card | Product id | Analog jacks the driver offers | mwadc arms with | Default `--adc0/1/2` | Status |
|---|---|---|---|---|---|
| Pro Capture HDMI | 0x104 | Component, S-video, composite (HD15 breakout) | Component | component-y / component-pr / component-pb | tested (docs 11–14) |
| Pro Capture DVI | 0x103 | VGA (analog RGB on the DVI-I connector) | VGA | vga-g / vga-r / vga-b | untested |
| Pro Capture AIO | 0x102 | VGA, Component, S-video, composite | Component | component-y / component-pr / component-pb | untested |
| Pro Capture Dual DVI | 0x107 | VGA, per channel (two channels; no line-in) | VGA | vga-g / vga-r / vga-b | untested |

Other products (SDI, Dual/Quad HDMI, 4K, …) have no ADV7842 analog path: `mwadc` refuses to arm them, and MISRC-GUI
does not list them.

## 2. What the driver does per card

All four cards run the same ADV7842 code: the product id (BAR0+0x08) picks a board type (AIO = 1, DVI = 2,
HDMI = 3, Dual DVI = 4), and each type builds the same ADV7842 front-end object with its own list of inputs.

**Inputs offered** (static tables behind each board class's input query):

| Card | Video inputs | Audio inputs |
|---|---|---|
| HDMI | HDMI, Component, Y/C, CVBS | HDMI, line in |
| DVI | DVI (as HDMI), VGA | HDMI, line in |
| AIO | SDI, HDMI, VGA, CVBS, Component, Y/C | SDI, HDMI, line in |
| Dual DVI (each channel) | DVI (as HDMI), VGA | HDMI |

On the AIO, Component, Y/C and line-in are listed only when its audio codec answers on I2C; without the codec the
list stops after CVBS.

**ADC input mux** (the one routine all four share, as AFE 0x03/0x04 writes):

| Input | Pins → ADC0 / ADC1 / ADC2 | `mwadc` names |
|---|---|---|
| VGA | Ain1 / Ain2 / Ain3 | `vga-g`, `vga-r`, `vga-b` |
| Component | Ain4 / Ain5 / Ain6 | `component-y`, `component-pr`, `component-pb` |
| Y/C | Ain10 / – / Ain12 | `svideo-y`, `svideo-c` |
| CVBS | Ain11 / – / – | `composite` |

This is ADI's reference wiring (UG-214 Table 7: graphics G = Ain1, R = Ain2, B = Ain3). Which VGA colour is on which
pin is that table's, not checked on a card. One exception, new in 4437: on the AIO, CVBS comes from Ain1 instead of
Ain11 when the audio codec does not answer (presumably a board variant without a codec).

The ADC reach of doc 13 §2 is a property of the chip and holds on every card: `vga-g` only reaches ADC0, `vga-r`
ADC1, `vga-b` ADC2.

**Signal detection** for VGA uses the FPGA's sync meter first, but only while it reports a sync; with nothing
connected it falls back to the ADV7842 STDI readback (CP 0xB1…0xB9), the same registers as for Component, which
mwadc fakes (doc 11 §3). The hidden I2C and BAR0 properties (0x40000005/6) are the same in 4323 and 4437.

**Dual DVI.** The card has two FPGAs, each its own PCI function (`PCI\VEN_1CD7&DEV_0007`, subsystem `…0000…` and
`…0001…`) with its own BAR0, I2C master and ADV7842 (on that master's bus 0, at the usual addresses). The SDK lists
them as channel 0 and 1 of one board, and the hidden I2C and BAR0 properties reach the ADV7842 of the channel whose
device they are sent to, so mwadc treats each channel as a card of its own: `mwadc-utils list` and MISRC-GUI name the second
"Pro Capture Dual DVI Ch 1"; the CLI selects it with `--card-channel 1`, the C API with `mwadc_open(dll, board, 1, -1)`. It has
no audio codec: line-in capture is refused (CLI `--a1-file`/`--a2-file`, `mwadc_audio_start`) and MISRC-GUI does not start it. Both
channels may report the board's serial; MISRC-GUI suffixes the second's device serial with `_CH1` so each keeps its
own settings.

## 3. "Version B" (firmware 2.x on HDMI and DVI)

The 4437 release notes list support for "version B" of the Pro Capture HDMI and DVI. In the driver that is a firmware
check only: the board picks its line-in codec from the firmware version (BAR0+0x00, as `mwadc-utils list` shows it):

| Card | Version A (WM8731 at I2C 0x34) | Version B (new codec at I2C 0x84) |
|---|---|---|
| HDMI, DVI | firmware < 0x20000 | firmware ≥ 0x20000 |
| AIO | firmware < 0x40000 | firmware ≥ 0x40000 |

Nothing else changes for mwadc: same ADV7842 setup, same input tables, same STDI readback. Line-in audio goes through
the SDK (which reports the sample rate), so the new codec needs no change either. `mwadc-utils list` prints the revision
the driver will assume (none for the Dual DVI, which has no codec). The cards tested so far run firmware 0x10022 (version A). Driver 4323 knows only the WM8731,
so a version B card needs 4437 or later.

## 4. What mwadc does differently per card

- `arm` selects the card's carrier input before applying the recipe: Component, or VGA on the DVI cards, which have no
  Component (the SDK refuses an input the card does not offer). The recipe then sets the ADC mux, graphics mode,
  free run and colour path itself; the only registers the driver's VGA setup writes differently from its Component
  setup are sync-source and sync-stripper selections (CP 0x85, AFE 0x15), which a forced free run does not use.
- `arm` warns when an ADC is set to a pin the card does not wire to a jack, and captures it anyway.
- The CLI's default inputs and MISRC-GUI's input menus follow the card (`Board::default_adc`, the GUI table's card
  mask). In MISRC-GUI a saved input the card does not have falls back to the card's first input (CH A) or off (CH B).

## 5. Risks on untested cards

- The driver might run an automatic adjustment for VGA (phase, position) that moves the capture window; `arm` checks
  the window (0, 0, cxTotal, lines) after locking and fails instead of capturing with gaps.
- The analog front end (coupling network, clamp behaviour, swing, crosstalk) of the DVI and AIO boards is unknown;
  docs 13 and 14 describe the HDMI card only. Check the levels (centre, gain) on the card before relying on them.
- Dual DVI: that the SDK reports the second FPGA as channel 1 of the same board (as the driver's board type 4 code
  suggests) is not verified; if it shows up as a separate board instead, it is listed as a plain card.
