# 02 — Hardware overview

Sources: Magewell firmware images `procapturehardware1.34.zip`, Linux driver `ProCaptureForLinux_1.3.4458`
(open shim + closed `ProCaptureLib_64.lib`), Windows driver `MWProCapture_Win10_4323`, ADV7842 datasheet and
UG-214, visual inspection by the owner (ADV7842 confirmed on the Pro Capture HDMI; FPGA is under a heatsink).

## Card family (PCI vendor 0x1CD7)

| PCI DEV | Model | FPGA (from bitstream IDCODE) | Analog in |
|---|---|---|---|
| 0x0002 | Pro Capture AIO | XC7A35T | yes |
| 0x0003 | Pro Capture DVI | XC7A35T | ? |
| **0x0004** | **Pro Capture HDMI** (this project) | **XC7A35T** (IDCODE 0x0362D093) | yes (component, S-video, CVBS, audio — the driver offers **no VGA** on this model, doc 11 §2) |
| 0x0005/6/9/0x13 | SDI / Dual SDI / Quad SDI / Mini SDI | XC7A35T | no |
| 0x0008/0x10/0x11 | Dual HDMI / Quad HDMI / Mini HDMI | XC7A35T | no |
| 0x0012 | HDMI 4K | XC7A35T | ? |
| 0x0017 | AIO 4K | XC7A35T | yes |
| 0x0014 / 0x0015 | AIO 4K+ / HDMI 4K+ | XC7A100T (0x03631093) | AIO: yes |
| 0x0025 | Hexa CVBS | XC7A35T | yes (6× CVBS) |
| 0x0027 | Dual SDI 4K+ | XC7K160T (0x0364C093) | no |
| 0x0028 | EZ100A | (not in 1.34 set) | yes |

Firmware product ID for the HDMI card: 0x104, hardware rev 'A'. Multi-input cards add a Pericom/Diodes
PI7C9X2G PCIe switch with its own EEPROM (irrelevant to this project).

## Main components on the Pro Capture HDMI (verified unless noted)

| Component | Role | Evidence |
|---|---|---|
| **Xilinx Artix-7 XC7A35T** | PCIe endpoint, video pipeline, DMA, I2C/SPI masters | IDCODE in all 1.34 bitstreams; `Reconfig CPLL` strings (GTP transceivers) |
| **ADI ADV7842** | HDMI 1.4 RX + 4× 12-bit/170 MHz ADC + SDP (composite decoder) + CP (component/graphics digitizer) | owner inspection; driver front-end `adv7842` with `adv7842_i2c_read` via FPGA I2C master |
| Winbond QSPI NOR, 4 MB (W25Q32-class) | FPGA configuration flash, golden + upgrade images | release notes "Winbond QSPI flash"; `cbStorage=0x400000`; JEDEC capacity byte 0x16 |
| Audio codec **WM8731** or **CL1026** | analog audio in (I2S to FPGA) | strings in closed lib (`wm8731`, `cl1026`); which one is fitted is unknown (likely WM8731) |
| **DS28E01** 1-Wire secure EEPROM | SHA-1 authentication of the card | `ds28e01_authenticate` in closed lib |
| Xilinx device DNA | second authentication factor | `xilinx_dna` in closed lib |
| On-board DRAM | framestore for the stock pipeline (size reported by FPGA at BAR0+0x28) | `xi_device_get_memory_size`, `xi_driver_get_onboard_heap` |
| PWM fan controller (no fan fitted on Pro Capture HDMI) | — | `pwm` strings |
| 28.63636 MHz crystal (at the ADV7842) | ADV7842 reference; source of the free-run sample clock | ADV7842 datasheet pin XTALP/XTALN |
| Reference oscillator for FPGA/PCIe | 100 MHz PCIe refclk from the slot + a local oscillator (frequency readable at BAR0+0x3C) | driver `xi_device_get_ref_clk_freq` |

Driver-side input routing (verified, doc 11 §3): Component Y/Pb/Pr → Ain4/5/6 (sync from SYNC2), CVBS → Ain11,
S-video Y/C → Ain10/Ain12. The ADV7842 → FPGA bus runs `OP_FORMAT_SEL=0x42` (36-bit 4:4:4 SDR, 12 bits/channel).

Verified on hardware (2026-11-19, two cards, product 0x104 rev A, firmware 0x10022): the Component inputs on the
breakout are live (green = Ain4, blue = Ain5); on-board memory 256 MB (BAR0+0x28 = 0x10000000); reference clock
187.5 MHz (BAR0+0x3C = 0x0B2D05E0); 8 framestore slots; core temperature ≈ 78–81 °C idle. The inputs behave as
AC-coupled with a weak internal pull (clamp-off resting level, doc 12 §4.5).

Still unverified: coupling-capacitor value and location (Q35); exact DRAM type (no MIG strings exposed).

## PCIe

- Single-lane Gen2 endpoint (driver probes one BAR, `BAR0`, memory-mapped, full size; link status readable at
  BAR0+0x18). Usable DMA bandwidth ≈ 350–400 MB/s.
- MSI interrupts (single vector), with a `disable_msi` module parameter fallback to legacy INTx.
- 64-bit DMA mask with 32-bit fallback.

## Analog signal path relevant to raw capture

```
bracket component     ─┐
bracket S-video/CVBS  ─┼─► ADV7842 12-channel input mux ─► clamp ─► optional AA filter ─► 12-bit ADC (×4)
                       │                                                           │
                       │                 ┌──────────── SDP (composite decoder, 8× oversampled, 4:2:2 out, NO raw)
                       │                 └──────────── CP  (component/graphics digitizer, 4:4:4 36-bit out)  ◄── we use this
                       │                                                           │
                       └──────── P[35:0], LLC, HS, VS, DE ─────────────────────────┴──► FPGA
bracket audio in ──► codec (WM8731/CL1026) ──► I2S ──► FPGA
```

The CP path at 1×1 (non-decimated) with DPP bypass is, functionally, three synchronous 12-bit ADCs with
programmable clamp and gain and no video processing. See `03-adv7842-raw-adc-path.md`.

## Why the multi-chip architecture (receiver chip → FPGA, separate audio codec)

On the Pro Capture HDMI, the ADV7842 **is** the HDMI receiver: HDMI goes straight into it, as do the analog video
inputs, and it hands the FPGA a parallel pixel bus plus I2S. The family as a whole uses different front-ends behind
the same FPGA design:

- ADV7842 (HDMI + analog), ADV7611/7619 (HDMI only)
- GV7601 (SDI)
- on the 4K+ models, HDMI received directly in the FPGA's transceivers (`xilinxhdmi`)

Reasons for this split (engineering judgement, consistent with the driver structure):

- **The ADV7842 has no analog audio ADC.** Its audio block only extracts audio from HDMI (I2S/S/PDIF/DSD out,
  datasheet). The bracket's analog line-in therefore needs a separate codec (WM8731/CL1026), which also feeds the
  FPGA over I2S.
- **The HDMI receiver function is hard to do in an FPGA:** TMDS equalisation and clock recovery, **HDCP keys**
  (a licensed key set that receiver ASICs ship pre-programmed), EDID/DDC/hot-plug, deep colour, InfoFrames. The
  ADV7842 adds a 10-bit 3D-comb composite decoder with TBC and a 170 MHz graphics digitiser. Building all of that
  in an XC7A35T would cost far more logic, licensing and validation than a ~$10 receiver chip.
- **What the FPGA is for** is what no off-the-shelf receiver does: the DDR framestore, scaling/CSC/deinterlacing,
  multiple output streams, low-latency partial-frame DMA, PCIe, timestamps, and mixing audio from several sources.
  The front-end/back-end split lets one FPGA design and one driver core (`xi_front_end_*` "feops" interface) serve
  ~20 card models: only the front-end chip and a small wrapper differ.
