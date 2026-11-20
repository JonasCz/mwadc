# 10 — References

## Local source material (not in this repo; keep alongside)

| File | What |
|---|---|
| `ADV7842.pdf` | ADI ADV7842 datasheet Rev. B (short form) |
| `UG-214.pdf` | ADI ADV7842 Hardware User Guide Rev. 0 — functional description with register fields (504 pages); omits some registers |
| `UG-206.pdf` | ADI ADV7842 Software User Guide Rev. 0, "I2C Register Maps" (232 pages) — per-map register tables; documents e.g. the analog clamp window CP 0xC6/0xC7 that UG-214 omits. |
| `ADV7842_Recommended_Settings_Rev1.8_17th_November_2010.pdf` | ADI *Register Settings Recommendations* Rev 1.8 (15 pages): source of the "ADI recommended" writes in mainline Linux (AFE 0x0C/0x12, CP 0xC3, HDMI equaliser/TMDS PLL), recommended manual gains (0x320 full range), list of otherwise undocumented registers. Nothing on disabling the analog clamp. Rev 2.0 (Oct 2013) also in vendor/ (`6574.ADV7842_Recommended_Settings_Rev2.0_241013.pdf`): same analog content. The "Rev 2.5, June 2010" Linux cites is the *ADV7604* document |
| `ADV7604_RecommendedSettings_Rev2.5.pdf` | ADV7604 *Register Settings Recommendations* Rev 2.5 (June 2010, 23 pages): the "Rev 2.5" cited by mainline adv7842.c; names the AFE 0x01 power-down blocks ("ref buffer/bandgap/clamps/sync strippers/input mux/output buffer") and the HDMI-mode AFE 0x0C/0x12 values |
| `ADV7604 HW RvF Aug'10.pdf` | ADV7604 hardware manual Rev F (409 pages): sibling chip, documents `VOLTAGE_CLAMP_EN` / `CURRENT_CLAMP_EN` (IO 0x30[7]/[3]), ESDP and external-clamp modes (doc 12 §4.2) |
| `ADV7842_API_Library.exe`, `ADV7604_API_Library.exe` | ADI API Library Rel 1.55.2.1 (C source inside an installer/MSI/CAB; extract, do not run), from docs.ampnuts.ru's mirror of ADI related data: per-map register field headers incl. defaults, ADI init tables (`_844_ini_hal.c`) |
| `AN-1180.pdf`, `AN-1260.pdf` | ADI app notes linked to the ADV7842 (post-production self-tests; crystal design) |
| `adv7842.c` | Linux mainline `drivers/media/i2c/adv7842.c` — reference init sequences, custom timing math, map addresses |
| `ProCaptureForLinux_1.3.4458.tar.gz` | Magewell Linux driver: GPL shim source + closed `ProCaptureLib_*.lib`, `public/*.h` ioctl definitions |
| `procapturehardware1.34.zip` | 22 `.mwf` firmware images + `MWUpgrade(_x64).exe` |
| `Magewell_Capture_SDK_Linux_3.3.1.1515.tar.gz` | `libMWCapture` headers/libs: firmware read/write API, `MWCommon.h` header structs |
| `MWProCapture_Win10_4323.zip` | Windows driver (strings: front-end classes, FourCC table, release notes on QSPI/firmware) |

## Key locations inside those files

- SDK `Include/LibMWCapture/MWCapture.h` ≈ lines 1650–1810: `MWGetFirmwareStorageInfo`, `MWEraseFirmwareData`, `MWReadFirmwareData`, `MWWriteFirmwareData`.
- SDK `Include/LibMWCapture/MWCaptureExtension.h` ≈ 536–588: `MWCAP_FIRMWARE_STORAGE(_CARD)`, `MWCAP_FIRMWARE_ERASE`.
- SDK `Include/LibMWCapture/MWCommon.h` 60–87 and driver `public/mw-common.h` 42–69: `MW_FIRMWARE_INFO_HEADER`, `MW_FIRMWARE_SECTION_HEADER`.
- Driver `public/mw-linux.h` 198–202, 257–260: `MWCAP_FIRMWARE_DATA`, firmware ioctls (`'X'` 10–13).
- Driver `public/mw-procapture-extension-private.h` 36–62, 89–92: I2C/GSPI diagnostic ioctls (`'P'`).
- Driver `sources/avstream/capture.c` 40–60: PCI device-ID table; 269–305: BAR0 map, MSI, DMA mask.
- Driver `sources/avstream/v4l2.c` 1591–1640: ioctl routing into the closed lib.
- Driver `public/mw-sg.h`: scatter-gather element.
- Closed lib symbols: `qspiflash_micron_*`, `xi_driver_firmware_data_*`, `xi_driver_i2c_*`, `xi_i2c_master_*`, `xi_spi_*`, `xi_pcie_dma_*`, `video_capture_*`, `adv7842_i2c_read`, `ds28e01_*`, `xilinx_dna*`, `wm8731*`, `cl1026*`.
- UG-214 sections: 3.3.12 PLL_DIV (p. 37), 6.3 analog input routing (p. 61–62), AA filters (p. 81–83), CP clamp (p. 295), CP gain (0x71–0x76), 9.x DPP bypass (p. 272), 10.13 free run (p. 369–376), 10.14 CP status (p. 376).
- ADV7842 datasheet: ADC specs (p. 5), LLC range (p. 10 timing table), pixel port modes (p. 24).

## Analysis artefacts (regenerable, not committed)

- Ghidra 12.2 headless decompilation of `ProCaptureLib_64.lib` (all functions → one C file), produced with
  `tools/re/DecompAll.java`; procedure in doc 11 §10. Key functions: `_SetInputType`, `_GetCPSignalStatus`,
  `_DetectSignalStatus`, `_SetAutoGraphics.part.25`, `_IsSupportedCustomVideoTiming.isra.17`, `_GetCaptureFrameID`,
  `_vpp_begin_get_frame`, `video_capture_StartInput`, `video_capture_StartVideoPipeline`,
  `video_capture_UpdateColorMatrix`, `mw_stream_ioctl` (private `'P'` ioctls), `_get_device_caps` (product → front-end).
- `.rodata` tables: `g_regItemsInit` (+0x2a80, ADV7842 init), `adwInputSources.*` (per-front-end input lists; HDMI card
  list at file offset 0x40470 in `ProCaptureLib_64.lib`).

## External

- vhs-decode wiki, RF Capture Hardware: https://github.com/oyvindln/vhs-decode/wiki/RF-Capture-Hardware
- Xilinx UG470 "7 Series FPGAs Configuration User Guide" (bitstream packets, MultiBoot/fallback, WBSTAR/IPROG)
- Xilinx XAPP1247 "MultiBoot with 7 Series FPGAs and SPI" (the golden/update scheme Magewell uses)
- Xilinx PG195 "DMA/Bridge Subsystem for PCI Express (XDMA)" + https://github.com/Xilinx/dma_ip_drivers
- LiteX / litepcie: https://github.com/enjoy-digital/litepcie
- openFPGALoader (JTAG, SPI flash via FPGA): https://github.com/trabucayre/openFPGALoader
- Project X-Ray (7-series bitstream database, IOB decoding): https://github.com/f4pga/prjxray
- hsdaoh (reference for sequence-tagged raw streaming): https://github.com/steve-m/hsdaoh
- MISRC (reference 2×12-bit capture device for vhs-decode): https://github.com/Stefan-Olt/MISRC
- Magewell Pro Capture Linux driver downloads: https://www.magewell.com/downloads/pro-capture

## Provenance of claims in these docs

- "Verified": read from a datasheet/header/source, or decoded from a binary with the scripts in `tools/`.
- "From disassembly": recovered from the closed `ProCaptureLib_64.lib` / `MWProCapture.sys`; offsets may be off by a
  base pointer; confirm on hardware.
- "Speculation": marked inline.
- "Measured" / "verified on hardware": from `mwadc` runs on two Pro Capture HDMI cards (2026-11-19); numbers and
  conditions in doc 09 ("Hardware log") and doc 12 §4.5, captures and viewer in `captures/2026-11-19/`.
