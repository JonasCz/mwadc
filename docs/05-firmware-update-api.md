# 05 — Firmware update API: backup and flashing over PCIe

Sources: SDK `Include/LibMWCapture/MWCapture.h` (lines ~1650–1810), `MWCaptureExtension.h`; driver
`public/mw-linux.h`, `sources/avstream/v4l2.c`; `ProCaptureLib_64.lib` symbols/disassembly.

## 1. Userspace API (libMWCapture, Linux SDK 3.3.1)

```c
MW_RESULT MWGetFirmwareStorageInfo(HCHANNEL h, MWCAP_FIRMWARE_STORAGE *info);
MW_RESULT MWEraseFirmwareData     (HCHANNEL h, DWORD cbOffset, DWORD cbErase);
MW_RESULT MWReadFirmwareData      (HCHANNEL h, DWORD cbOffset, BYTE *pbyData, DWORD cbToRead, DWORD *pcbRead);
MW_RESULT MWWriteFirmwareData     (HCHANNEL h, DWORD cbOffset, BYTE *pbyData, DWORD cbData);

typedef struct { DWORD cbStorage;       // 0x400000 on Pro Capture HDMI
                 DWORD cbEraseBlock;    // 0x1000  (4 KB sector)
                 DWORD cbProgramBlock;  // 0x100   (256 B page)
                 DWORD cbHeaderOffset;  // cbStorage - 0x10000 = 0x3F0000
               } MWCAP_FIRMWARE_STORAGE_CARD;   // union MWCAP_FIRMWARE_STORAGE
```

Channel handle: `MWCaptureInitInstance(); MWRefreshDevice(); MWGetChannelCount(); MWGetDevicePath(i, path);
MWOpenChannelByPath(path)`. Static libs in `Lib/x64/libMWCapture.a`; `Lib/gen_shared.sh` builds a `.so`.

## 2. Kernel path

Device node: the V4L2 video node of the card (`/dev/videoN`, driver "ProCapture"); ioctls are routed
`xi_ioctl → os_args_usercopy → _mw_stream_ioctl → mw_stream_ioctl (closed lib)`.

| ioctl (`public/mw-linux.h`) | code | struct | closed-lib function |
|---|---|---|---|
| `MWCAP_IOCTL_GET_FIRMWARE_STORAGE` | `_IOR('X',10)` = 0x4010580A | `MWCAP_FIRMWARE_STORAGE` | `xi_driver_get_firmware_storage_info` → `qspiflash_micron_GetStorageInfo` |
| `MWCAP_IOCTL_SET_FIRMWARE_ERASE` | `_IOW('X',11)` = 0x4008580B | `MWCAP_FIRMWARE_ERASE{cbOffset,cbErase}` | `xi_driver_set_firmware_erase` → `qspiflash_micron_EraseRange` |
| `MWCAP_IOCTL_SET_FIRMWARE_DATA` | `_IOW('X',12)` = 0x4010580C | `MWCAP_FIRMWARE_DATA{offset,size,data}` | `xi_driver_firmware_data_write` → `qspiflash_micron_Write` |
| `MWCAP_IOCTL_GET_FIRMWARE_DATA` | `_IOWR('X',13)` = 0xC010580D | `MWCAP_FIRMWARE_DATA` | `xi_driver_firmware_data_read` → `qspiflash_micron_Read` |

Flash driver (`qspiflash_micron_*`, generic SPI-NOR despite the name) over the FPGA's SPI controller at BAR0+0x1C0
(20 MHz SPI clock): JEDEC ID `0x9F` (capacity byte 0x15=2 MB … 0x19=32 MB), read `0x03` / fast read `0x0B`, WREN `0x06`,
page program `0x02`, RDSR `0x05`, sector erase (4 KB), chip erase `0xC7`; 3- and 4-byte addressing supported.

## 3. Checks and protections — there are none worth the name

- Read/erase/write only clamp `offset + length ≤ cbStorage`.
- `IsValidFirmwareHeader` (magic `MWFH` + product ID/version) is used **only on the read side** to locate the info header
  for `mwcap-info`; it never gates writes.
- No signature, CRC, or Factory-region protection in driver or lib. Product-matching is done by `MWUpgrade` in userspace.
- No capability check on the ioctls beyond being able to open the device node.

The FPGA/flash themselves provide the only safety: Xilinx fallback to the golden image (see 04).

## 4. Backup procedure (do this first, before any experiment)

1. Install the Linux driver (`ProCaptureForLinux_1.3.4458`, DKMS) and build the SDK shared lib.
2. Small C tool (to be written in `tools/`): open channel, `MWGetFirmwareStorageInfo`, loop
   `MWReadFirmwareData(off, buf, 0x10000)` over `cbStorage`, write `backup_<serial>_<date>.bin`.
   Alternatively call the ioctls directly on `/dev/videoN` with the structs above (no SDK dependency).
3. Validate: parse the dump — `MWFH` header at 0x3F0000 (`tools/parse_mwf.py` logic applies to the header part),
   sync word at 0x001050 and at 0x200030, BOOT.2 at 0x001000 decodes to `WBSTAR=0x200000, IPROG`. Compare the two
   bitstream slots with `pro_capture_hdmi_rev_a_1_34.mwf` sections (should match if the card runs 1.34).
4. Keep ≥2 copies off the machine.

## 5. Flashing a custom bitstream

Input: Vivado `.bit` → strip the header to a raw `.bin` (`write_cfgmem -format BIN -interface SPIx4` or
`write_bitstream -bin_file`), big-endian word order as in the Factory image (verify the first bytes match the
`FF FF FF FF … AA 99 55 66` bus-width/sync pattern). Size must be ≤ 0x1F0000 (fits: a full XC7A35T image is ~2.19 MB
uncompressed — **note** that is *larger* than Magewell's 1.68 MB; use `BITSTREAM.GENERAL.COMPRESS TRUE` or check that
the slot 0x200000–0x3EFFFF (0x1F0000 = 2,031,616 bytes) holds it; compressed images of a small design are far smaller).

Sequence (mirrors Magewell's own updater):
1. `MWEraseFirmwareData(0x000000, 0x1000)` — remove the sync sector so an interrupted update boots Factory.
2. `MWEraseFirmwareData(0x200000, roundup(size, 0x1000))`; `MWWriteFirmwareData(0x200000, image, size)` in ≤ page-multiple
   chunks; read back and compare.
3. `MWWriteFirmwareData(0x000000, upgrade_boot1_sector, 0x1000)` — the 4 KB sector containing the sync word (take it from
   the `Upgrade.BOOT.1` section of the .mwf, or from the backup).
4. Trigger reconfiguration: power-cycle (cold), or write the FPGA reconfig trigger (BAR0+0x24, `xi_device_reconfig`,
   exposed as `MWSetPostReconfig` in the SDK) — a warm IPROG; the PCIe link will drop and the host must rescan
   (`echo 1 > /sys/bus/pci/rescan`), and some hosts need a reboot after a device disappears.

To **restore** Magewell firmware: write the `Upgrade.FPGA` section back to 0x200000 (steps 1–3 with the original data), or
simply erase 0x200000+ so fallback boots the Factory image.

## 6. Reference: ADV7842 and GSPI diagnostic ioctls (same header family)

Documented in `07-userspace-adv7842-access.md`.
