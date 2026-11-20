# 07 — Driving the ADV7842 from userspace with the stock firmware

Purpose: validate the raw-ADC register recipe (doc 03) **before** writing any FPGA code, using the diagnostic
I2C ioctl that the Magewell Linux driver already provides.

Sources: `public/mw-procapture-extension-private.h`, `v4l2.c` ioctl routing, closed-lib symbols
`xi_driver_i2c_read_regs / i2c_write_regs → xi_i2c_master_read_regs/write_regs`, Linux `adv7842.c` for the
sub-map address scheme.

## 1. The diagnostic ioctls

```c
// public/mw-procapture-extension-private.h  (ioctl type 'P', enum starts at 1:
// GET_I2C_REGISTER_NUM = 22, SET = 23, GET_GSPI = 24, SET_GSPI = 25)
// Verified codes (mw_stream_ioctl in the closed lib): GET 0xC0125016, SET 0x40125017 — struct is #pragma pack(1), 18 bytes.
typedef struct _MWCAP_DEVICE_I2C_S {
    int   iChannel;
    BYTE  byDevAddr;     // 8-bit (write) address, as the lib itself uses: IO 0x40, CP 0x44, AFE 0x4C, SDP 0x90 …
    BYTE  byRegAddr;     // 8-bit sub-address
    int   iSize;         // bytes
    BYTE *pData;
} MWCAP_DEVICE_I2C_S;
#define MWCAP_IOCTL_GET_I2C_REGISTER_ID  _IOWR('P', GET_I2C_REGISTER_NUM, MWCAP_DEVICE_I2C_S)
#define MWCAP_IOCTL_SET_I2C_REGISTER_ID  _IOW ('P', SET_I2C_REGISTER_NUM, MWCAP_DEVICE_I2C_S)

typedef struct _MWCAP_DEVICE_GSPI_S { DWORD dwChipSelects; WORD wRegAddr; WORD wData; } MWCAP_DEVICE_GSPI_S;
#define MWCAP_IOCTL_GET_GSPI_REGISTER_ID _IOWR('P', GET_GSPI_REGISTER_NUM, MWCAP_DEVICE_GSPI_S)
#define MWCAP_IOCTL_SET_GSPI_REGISTER_ID _IOW ('P', SET_GSPI_REGISTER_NUM, MWCAP_DEVICE_GSPI_S)
```

Issued on `/dev/videoN` (same path as all `'X'`/`'P'` ioctls: `xi_ioctl → mw_stream_ioctl`). No privilege check beyond
opening the node. They go straight to the FPGA I2C master at BAR0+0xC0, i.e. to the same bus the firmware uses for the
ADV7842. Caveat: the closed lib's own ADV7842 state machine keeps running (input detection, CP auto-graphics). The exact
list of registers it re-writes at run time — and the ones it never touches (free-run, DPP bypass, AA filters, manual
clamp) — is in doc 11 §3. Select the input first, disable input scanning (`MWSetInputSourceScan(FALSE)`), then write.

## 2. ADV7842 I2C map addresses

The ADV7842 is a multi-map device: the IO map lives at the chip's hardware address (0x20 or 0x21 7-bit depending on
the ALSB pin; Linux default 0x20 → 8-bit 0x40); all other maps are at addresses *programmed* into IO registers:

| IO reg | map | Linux-driver default (8-bit) |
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

**Verified from the lib's init table (`g_regItemsInit`, doc 11 §3): Magewell programs exactly the defaults above**, so
UG-214's "Addr 44 (CP)" notation can be used directly with the ioctl. Confirmed on hardware (Windows hidden property
0x40000005, 2026-11-19): 11/11 map addresses at the defaults, from a non-elevated process. This I2C path never reports a
NACK (absent addresses read 0x00), and one write takes ≈ 317 µs (the FPGA's I2C master).

## 3. Proof-of-concept plan (stock bitstream, no flashing)

> **Superseded in part by doc 11.** Reverse engineering showed: the Pro Capture HDMI offers Component/Y-C/CVBS but
> **not VGA**; a free-running ADV7842 is only accepted as a "signal" in VGA mode with the private HD-sync-meter
> option; and frames must be read by **explicit framestore slot index** to avoid the No-signal/Locking placeholder
> images. Use the recipes in doc 11 §7 (route B: unmodified driver + sync donor; route A: 4-byte lib patch, no
> external signal). The steps below remain valid as a characterization sequence.

Goal: see live ADC samples from an analog input with the CP free-running at a chosen rate, captured through the
normal V4L2 path as RGB 4:4:4 8-bit (or P210 10-bit) frames.

1. Driver + SDK installed; `mwcap-info` shows the card; select the analog input (VGA/component or CVBS) with
   `MWSetInputSource` / `mwcap-control`.
2. Read back IO 0x00/0x01 (VID_STD/PRIM_MODE) and the map addresses; dump CP 0xFF (status) and 0xBF.
3. Program graphics mode with a custom timing the stock FPGA accepts (e.g. "1024×768 @ ~50 Hz" at 40 MHz LLC:
   `PLL_DIV_RATIO = 1431`, `CH1_FR_LL = 1024`, active window registers set so the FPGA sees a sane DE: width 1024
   → CP 0x26–0x29; height ~768 → 0xA5–0xA7, 0xAB/0xAC). The stock pipeline needs DE/HS/VS to look like a VGA mode,
   so for the PoC keep DE active over most of the line (blanking samples are lost; fine for a test).
4. Force free-run, disable default colour, bypass DPP, manual gain/clamp, AA filter off (register list in doc 03).
5. Set the capture format to RGB 4:4:4 (`MWCAP_FOURCC_RGB24/RGBA`) or `P210`, grab frames. Each pixel's R/G/B (or
   Y/Cb/Cr) is a sample of ADC A/B/C; successive pixels are successive samples at F_LLC.
6. Feed a known signal (function generator sine into the composite jack routed to ADC0 via `ADC0_SW_MAN = Ain11`, or an
   RF tap) and check amplitude/linearity/spectrum of the sample stream; watch for clamp-induced DC steps per line.

Outcomes this settles: free-run data path (Q1 in doc 09), clamp behaviour (Q2), achievable LLC range with the stock
FPGA's input logic, which AIN pins the bracket connectors map to, and whether the Magewell lib fights the settings.

Expected limitation: ≤10 bits and per-line blanking gaps because of the stock pipeline — not a capture device yet,
but a complete characterization of the ADC path.

## 4. Tool to write

`tools/adv7842_i2c.py` (planned): thin Python `ioctl` wrapper (`fcntl.ioctl` + `struct`) exposing
`rd(map, reg, n)` / `wr(map, reg, bytes)` with map names, plus a `freerun(fs_hz, ain=...)` helper that computes
`CH1_FR_LL`/`PLL_DIV_RATIO` and applies the doc-03 recipe. Must read the IO 0xF1–0xFE map addresses at start.
