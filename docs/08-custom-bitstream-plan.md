# 08 — Custom bitstream: design, toolchain, pin mapping, risks

Written for a reader who is comfortable with software/driver work but new to FPGA development.

## 1. What a bitstream is, in this context

An FPGA is a sea of configurable logic, block RAM, clock managers and I/O pins. The bitstream is the file that
"wires" them into one specific circuit; it is loaded from the QSPI flash at power-on. Replacing it replaces the
*hardware* the host sees: the PCIe endpoint, the DMA engine, the I2C master — everything Magewell built is gone
unless we rebuild it. That is the point: we only need a small fraction of it.

Our XC7A35T is the same chip as on hobby boards (Digilent Arty A7-35T, Alinx AX7035, QMTech…), so the free Xilinx
**Vivado ML Standard** edition supports it, and there are many reference designs for "PCIe DMA streaming on Artix-7".
Think of the Magewell card as an Arty A7 that happens to sit in a PCIe slot with an ADV7842 and an audio codec attached.

## 2. Block diagram of the custom design

```
                 ┌────────────────────────────────────────────────────────────────────────┐
 ADV7842 ───────►│ IOB registers on LLC  ─► 36-bit → packer (3×12b or 2×8b…) ─► FIFO ─┐   │
  P[35:0], LLC   │                                                                   ▼   │
  (ignore DE/HS/VS)                                                       sequence/CRC   │
                 │                                                           tagger      │
 codec I2S ─────►│ I2S RX ─► 2×24b @48k ─► FIFO ─────────────────────────────►  mux ──►  │  PCIe Gen2 x1
                 │                                                            DMA core   │◄──► host
 ADV7842 I2C ◄──►│ I2C master (AXI IIC, or 2 GPIO bits bit-banged from the host)         │
                 │ GPIO: ADV7842 reset/INT, codec control, LEDs                           │
 QSPI flash  ◄──►│ SPI master (re-flash) + ICAPE2 (IPROG trigger = "reconfig" register)   │
                 └────────────────────────────────────────────────────────────────────────┘
```

Clocking: the ADV7842 drives **LLC** (12.8–170 MHz) into the FPGA — that is the sample clock domain; a small
async FIFO crosses into the PCIe user clock (62.5/125 MHz for XDMA x1). Everything else (I2S, I2C) is slow.

Data rates: 3 ch × 12 bit × 40 MSPS = 180 MB/s; 3 × 12 × 65 MSPS = 293 MB/s; 2 × 8 × 100 MSPS = 200 MB/s;
PCIe Gen2 x1 sustained ≈ 350–400 MB/s. Audio 2 × 24 bit × 48 kHz = 0.3 MB/s. So 3×12-bit at ~65 MSPS or
2×12-bit at ~100 MSPS is the practical ceiling; vhs-decode needs far less.

Drop detection: tag every N-sample block with a 32-bit sequence counter (and optionally CRC) — the one feature that
distinguishes archival-grade capture from "it usually works".

## 3. PCIe/DMA core options

| Option | Pros | Cons |
|---|---|---|
| **Xilinx XDMA IP** (free with Vivado) | Drop-in Gen2 x1 endpoint + SG-DMA; Xilinx `dma_ip_drivers` Linux driver exposes `/dev/xdma0_c2h_0` as a stream — capture is `dd` or 50 lines of C; AXI-Stream input is exactly what our FIFO produces | closed IP (but free), driver is out-of-tree |
| **LiteX / litepcie** | fully open (Python-generated gateware + Linux driver), proven on Artix-7 PCIe boards | LiteX learning curve, Vivado still needed for the 7-series PCIe hard block |
| Mimic Magewell's own DMA descriptor format and reuse their driver | no new host driver | undocumented, closed-lib dependency, authentication checks — not worth it |

Recommendation: XDMA first (fastest route to data), with a **new PCI vendor/device ID** (any unused pair, or
0x1CD7 with an unused DEV) so the Magewell driver does not bind. BAR0 (XDMA "user" AXI-Lite) carries the control
registers: I2C/GPIO/SPI, sample-format select, run/stop, status, IPROG trigger.

## 4. The real work: the pin map (XDC constraints)

Vivado needs the package pin for every signal. Nothing is documented, but there are three complementary routes,
none requiring removal of the heatsink or probing under BGAs:

1. **Fixed/known pins first.** PCIe TX/RX/refclk use the GTP transceivers (XC7A35T-FGG484 has one GTP quad; the lane and
   refclk pins are a handful of candidates — and a wrong guess simply fails to enumerate, harmlessly). QSPI config pins
   (CCLK, DIN/D00–D03, FCS_B) are dedicated/fixed on 7-series. JTAG is fixed.
2. **Boundary-scan sniffing (preferred).** With the *stock* bitstream running and an analog source applied, use JTAG
   (`openFPGALoader`/`urjtag`/`openocd` SAMPLE/PRELOAD) to repeatedly sample all I/O pins; the 36 pins toggling at the
   pixel rate are P[35:0] (order recovered by feeding a ramp/known pattern — e.g. the ADV7842's own free-run default colour
   or test pattern), one pin toggling at LLC is the clock input (it will be on a clock-capable `MRCC/SRCC` pin), I2C
   SDA/SCL are the two pins with 100 kHz bursts after reset, I2S has BCLK/LRCLK/DATA, etc. Requires locating the JTAG
   header/test pads on the PCB (4–6 pads near the FPGA; common on Magewell boards for production programming).
3. **Bitstream I/O extraction.** The stock bitstream is unencrypted; with Project X-Ray/`prjxray` tools (or the simpler
   trick of reading the IOB configuration frames) one can list which IOBs are configured as input/output, their I/O
   standard and drive, and which are clock inputs. Combined with (2) this fixes I/O standards (ADV7842 DVDDIO can be
   1.8/2.5/3.3 V — the P-bus LVCMOS level must match or you get marginal/no data).

Also identify from the board: the ADV7842's RESET and INT1/INT2 lines (GPIO), its ALSB strap (I2C address 0x20/0x21),
the codec type (WM8731 vs CL1026 — read the chip marking near the audio jack) and its MCLK source (if the FPGA must
supply MCLK, generate 12.288 MHz from an MMCM).

A DRAM framestore is **not** needed; leave the DRAM pins unconstrained.

## 5. Development/validation path

1. Backup flash (doc 05). Locate JTAG. Build the XDMA "stream a counter to host" example for the XC7A35T with the
   recovered PCIe pins; load via **JTAG into SRAM only** (volatile — power-cycle restores Magewell) and check enumeration
   and throughput. This step de-risks PCIe without touching flash.
2. Add I2C master + GPIO; from the host, run the ADV7842 free-run recipe (doc 03) and verify LLC is present on the FPGA
   (count LLC edges against the PCIe clock and read the counter: measures F_LLC directly).
3. Add the 36-bit capture path; stream raw samples; verify with a function generator, then an RF tap. Tune LLC→P-bus
   setup/hold with the ADV7842's `LLC_DLL_PHASE` or an IDELAY on the FPGA side.
4. Add I2S audio, sequence tags, final packing formats; write the small userspace capture tool that emits vhs-decode
   compatible files (8/16-bit raw per channel, or interleaved) with drop reporting.
5. Add SPI-flash write path + ICAPE2 IPROG register. Only then flash to the Upgrade slot (doc 04/05); verify fallback by
   deliberately flashing a corrupted image once.

## 6. Risks and unknowns

| Risk | Impact | Mitigation |
|---|---|---|
| ADV7842 CP free-run does not pass live ADC data | project dead unless HS can be generated internally some other way | PoC with stock firmware (doc 07) **before** any FPGA work; fallback: the FPGA drives HS_IN1 (only if routed to the FPGA — check) or use SDP-locked LLC with CVBS… (no raw) |
| Clamp/gain behaviour on RF | DC wander, clipping | Measured with the stock firmware (doc 12 §4.5): the analog clamp is inside the ADV7842, so a custom bitstream does not change it. Clamp off is clean (≈ 444-step swing); the bias network of doc 12 §4.3 gives the full range |
| Pb/Pr LSB loss | 9-bit channels | measured on the stock path (Q16); if it happens in the FPGA, a custom bitstream gets 12 bits on every channel (Q38) |
| Wrong I/O standard / timing on the P-bus | garbage data | derive from stock bitstream IOB config; DLL phase sweep |
| No JTAG access found | pin-map route 2 and brick recovery harder | route 3 + careful first flash with SPI write path included |
| PCIe hard-block pinout guess | enumeration fails | volatile JTAG loads only until it works |
| Flash slot size | custom image must fit 0x1F0000 bytes | enable bitstream compression; a small design compresses far below 1 MB |
| Magewell driver binding to the card / auth | none with a new PCI ID | — |
| Thermal | less logic than stock → cooler | — |

## 7. Effort estimate

For someone with prior Vivado experience: pin map 1–2 weekends (given JTAG access), XDMA bring-up 1 weekend,
capture path + I2C + host tool 1–2 weekends, audio/packing/flash path 1 weekend. For a first-time FPGA developer add
the XDMA tutorial on a Digilent Arty/any Artix PCIe dev board as a warm-up. HDL volume is small (hundreds of lines
plus IP); the schedule is dominated by board reverse-engineering and bring-up, not by logic design.
