# 04 — Firmware images, flash layout, MultiBoot and recovery

Sources: `procapturehardware1.34.zip` (22 `.mwf` images + `MWUpgrade*.exe`), `MWCommon.h` (SDK) /
`public/mw-common.h` (driver) for the header structs, disassembly of `ProCaptureLib_64.lib` for the
flash routines, Xilinx UG470 (7-series configuration) for the bitstream/MultiBoot semantics.
Parsed output for all images: `data/ALL_MWF_LAYOUT.txt` (generated with `tools/parse_mwf.py`).

## 1. `.mwf` container format (verified against the headers)

```c
#pragma pack(push, 1)
typedef struct { DWORD dwMagic;          // 'MWFH'
                 DWORD dwCheckSum;
                 WORD  wVersion;         // 3
                 WORD  cbHeader;         // total header length (0x161 for 7 sections)
                 WORD  wProductID;       // 0x104 = Pro Capture HDMI
                 CHAR  chHardwareVersion;// 'A'
                 BYTE  byFirmwareID;
                 DWORD dwFirmwareVersion;// 0x00010022 = 1.34
                 CHAR  szProductName[64], szFirmwareName[64];
                 WORD/BYTE build date+time; BYTE reserved; BYTE cSections; } MW_FIRMWARE_INFO_HEADER; // 157 bytes
typedef struct { CHAR  szName[16];
                 DWORD cbOffset;         // DESTINATION OFFSET IN FLASH
                 DWORD cbSection;        // length
                 DWORD dwCheckSum; } MW_FIRMWARE_SECTION_HEADER;                                  // 28 bytes, up to 16
#pragma pack(pop)
```

Section payloads are stored **sequentially** in the file after `cbHeader` (not at `cbOffset`). `dwCheckSum` is a plain
byte sum (4096 × 0xFF = 0x000FF000 for the erased-pad sections).

## 2. Flash map — Pro Capture HDMI rev A, 4 MB QSPI

| flash offset | section | size | content |
|---|---|---|---|
| 0x000000 | Factory.BOOT.1 / Upgrade.BOOT.1 / Upgrade.CLR.1 | 0x1000 | 4 KB; all 0xFF in Factory and CLR variants; the Upgrade variant has the Xilinx sync word `AA 99 55 66` inside (checksum delta = exactly those 4 bytes) |
| 0x001000 | Factory.BOOT.2 | 0x20 | **MultiBoot header**, see below |
| 0x001020 | Factory.FPGA | 0x19A580 (1,680,768) | golden XC7A35T bitstream, sync word at +0x30 |
| 0x19B5A0–0x1FFFFF | — | — | unused |
| 0x200000 | Upgrade.FPGA | 0x19A580 | upgrade bitstream (byte-identical to Factory in the 1.34 file) |
| 0x39A580–0x3EFFFF | — | — | unused (≈ 350 KB spare after a 1.68 MB image; 0x1F0000 total available in the slot) |
| 0x3F0000 | info header | ≤0x10000 | `MWFH` header copy that `mwcap-info` reads (`cbHeaderOffset = cbStorage − 0x10000`) |
| 0x3F1000 | Factory.CLR.1 | 0x1000 | 0xFF pad |

The 4K+ cards (XC7A100T, ~3 MB bitstreams) use 8 MB flash with the upgrade slot at 0x400000; the parsed table for every
model is in `data/ALL_MWF_LAYOUT.txt`.

## 3. The MultiBoot header (decoded from `Factory.BOOT.2`, big-endian 32-bit words)

```
20000000  NOP
30020001  Type-1 write, 1 word, register 0x10 = WBSTAR
00200000      WBSTAR = 0x00200000   (warm-boot start address → Upgrade.FPGA)
30008001  Type-1 write, 1 word, register 0x04 = CMD
0000000F      CMD = IPROG           (internal PROGRAM: restart configuration from WBSTAR)
20000000  NOP ×3
```

Raw bytes are in `data/hdmi_rev_a_factory_boot2_multiboot_header.bin`. This is the standard Xilinx 7-series
"golden image + update image" scheme (XAPP1247):

1. Power-on: the FPGA reads flash from address 0, finds the sync word (placed in sector 0 by the updater), executes the
   header → IPROG → reloads from 0x200000 → runs the **Upgrade** bitstream.
2. If the Upgrade bitstream fails (CRC error, no sync, timeout, wrong IDCODE), the configuration logic sets
   `BOOTSTS.FALLBACK`, reloads from address 0 and this time **ignores the IPROG**, so it continues to the Factory bitstream at
   0x001020 → card boots the **golden** image.
3. Magewell's updater is power-fail safe: it first erases sector 0 (`Upgrade.CLR.1`, removing the sync word so a reboot
   skips the header and boots straight into Factory), writes the new Upgrade.FPGA at 0x200000, then rewrites sector 0 with
   the sync word (`Upgrade.BOOT.1`).

## 4. Bitstream facts (from `Factory.FPGA`)

- 7-series format, big-endian words, bus-width detection pattern + sync word at +0x30, `IDCODE = 0x0362D093` (XC7A35T),
  `COR0 = 0x06603FE5`, uncompressed single FDRI block, **not encrypted**, no bit-swap. Internal WBSTAR = 0 (the jump is only
  in the external BOOT.2 header).
- ~1.68 MB matches a full XC7A35T configuration (17.5 Mbit ≈ 2.19 MB uncompressed; Magewell's image is smaller because it
  is a `.bin` without the `.bit` header and may omit trailing frames — immaterial).
- Because it is unencrypted it can be inspected (e.g. with `bitparse.py` or Project X-Ray tooling) to recover I/O constraints
  (which pins are configured as inputs/outputs and with which I/O standard). This is one route to the pin map; see 08.

## 5. Recovery model for custom bitstreams

- Write custom images **only to the Upgrade slot (0x200000, max 0x1F0000 bytes)**. Never touch 0x000000–0x19B5A0
  (sync sector, BOOT.2, Factory bitstream) or 0x3F0000+ (info header). Then:
  - bad/unloadable image → automatic fallback to Factory → card enumerates as a normal Pro Capture → re-flash via SDK.
  - loadable image that lacks a working PCIe/flash path → *not* auto-recoverable: the FPGA is running your design, the
    Magewell driver can't talk to it. Mitigations: (a) include a tiny SPI-flash write path (or at least "erase sector 0" =
    disable the header) in every custom design from the first revision; (b) locate the JTAG header/test points (TMS/TCK/
    TDI/TDO on the XC7A35T) so `openFPGALoader` can reprogram the QSPI through the FPGA regardless of its contents; (c) a
    hardware trick: shorting the flash's data line during power-up forces a configuration failure → fallback, but that
    only helps if the *header* is what you want to skip — not applicable when the custom image itself boots fine.
- Before anything: dump all 4 MB with the SDK (`05-firmware-update-api.md`), verify the dump parses as a valid `MWFH`
  header at 0x3F0000 and contains the sync word at 0x001050 (= 0x1020 + 0x30), store multiple copies.

## 6. Tools

- `tools/parse_mwf.py <file.mwf> [outdir]` — prints the header and section table; with `extract` writes each section.
- `tools/bitparse.py <bitstream.bin>` — walks the 7-series config packets after the sync word (IDCODE, COR0, CMD, WBSTAR…).
- `tools/bootdec.py <boot2.bin>` — decodes the 32-byte MultiBoot header.
