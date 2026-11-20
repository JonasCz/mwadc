# 07 — Register access from userspace with the stock driver

The stock driver exposes the card's I2C bus (ADV7842) and its FPGA registers to unprivileged userspace, on Linux as
private ioctls and on Windows as hidden KS properties. Everything in doc 11 runs through these; the signed driver is
never modified.

## 1. Windows: hidden KS properties (verified in `MWProCapture.sys`, used by `mwadc`)

Property set **`{3A45B930-FF5C-42AA-A5A2-43771B93EBEF}`** (`MWCAP_PROPSETID_FILTER`) on the channel's device interface,
sent with `DeviceIoControl(IOCTL_KS_PROPERTY)` (or `IKsControl::KsProperty`), Flags = GET (1) or SET (2). Besides the
public IDs 0–76 it has hidden IDs:

| ID | Request after the 24-byte KSPROPERTY | Data | Function |
|---|---|---|---|
| **0x40000005** | `u32 channel; u8 dev8; u8 reg` | ≥ 1 byte, at most 256 − reg | ADV7842 I2C read (GET) / write (SET) through the card's I2C master |
| **0x40000006** | `u32 offset` | u32 | BAR0 register read / write. **No bounds check**: a bad offset can crash Windows; `mwadc` reads only offsets the driver itself reads and never writes |
| 0x40000007 | `u32 cs; u16 reg` | u16 | GSPI register |
| 0x40000001/2/4/8 | offset words | bytes | the card's ID/authentication EEPROM. **Do not write** |

Confirmed on hardware: works from a non-elevated process on a second handle opened next to the SDK's; channel field 0.
This I2C path never reports a NACK (absent addresses read 0x00), and one write takes ≈ 317 µs.

Driver settings that Linux sets by ioctl are registry values on Windows, read at device start, under
`HKLM\SYSTEM\CurrentControlSet\Services\ProCapture\Pro Capture HDMI\Board N, Channel 0` (`InputSourceScan`,
`EnableHPSyncMeter`, `FrameDurationChangeThreshold`, `VideoSyncSliceLevel`, …). `mwadc` needs none of them.

## 2. Linux: private ioctls (verified in the closed lib)

Issued on `/dev/videoN`, no privilege check beyond opening the node:

| ioctl | Code | Argument |
|---|---|---|
| `GET_I2C_REGISTER` | **0xC0125016** | packed `{int channel; u8 dev8; u8 reg; int size; u8 *data}` (18 bytes) |
| `SET_I2C_REGISTER` | **0x40125017** | same |
| `GET/SET_GSPI_REGISTER` | 0xC0085018 / 0x40085019 | `{u32 cs; u16 reg; u16 data}` |
| `GET/SET_ENABLE_HD_SYNC_METER` | 0x80015005 / 0x80015006 | u8 |
| `GET/SET_FRAME_DURATION_CHANGE_THRESHOLD` | 0x80045007 / 0x40045008 | u32 (100 ns units) |

BAR0 is reachable on Linux through `mmap` of `/sys/bus/pci/devices/<bdf>/resource0` as root (blocked under kernel
lockdown).

## 3. ADV7842 I2C map addresses

The IO map sits at the chip's hardware address (8-bit 0x40); every other map's address is programmed into IO 0xF1–0xFE.
Magewell programs the ADI defaults (init table `g_regItemsInit`, confirmed on hardware), so UG-214's "Addr 44 (CP)"
notation can be used directly with 8-bit addresses:

| IO reg | Map | Address |
|---|---|---|
| 0xF1 | SDP | 0x90 |
| 0xF2 | SDP_IO | 0x94 |
| 0xF3 | AVLINK | 0x84 |
| 0xF4 | CEC | 0x80 |
| 0xF5 | INFOFRAME | 0x7C |
| 0xF8 | AFE | 0x4C |
| 0xF9 | REPEATER | 0x64 |
| 0xFA | EDID | 0x6C |
| 0xFB | HDMI | 0x68 |
| 0xFD | CP | 0x44 |
| 0xFE | VDP | 0x48 |

Moving maps is what the capture sequence uses (doc 11 §3). The IO map cannot move, so a wrong move can always be undone
through it; IO 0xFF[7] (`MAIN_RESET`) or a power cycle restores the defaults as a last resort.

The lib keeps running its own ADV7842 state machine while we write registers; which registers it rewrites and which it
never touches is listed in doc 11 §2. Keep input scanning off.
