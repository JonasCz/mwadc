# USB capture devices — reverse engineering & raw-capture feasibility

Analysis of the Magewell **USB capture families** as raw-ADC capture platforms for vhs-decode, sibling to the
PCIe Pro Capture work in `docs/`. All RE was done on the OrbStack `re` machine (Ghidra 12.2 headless);
decompiled outputs are in `usb/decompiles/`, raw material in `usb/firmware/` (gen-1) and the re machine
(`~/usb`, project `~/usb/ghusb`).

Sources: `vendor/usb-devices/` (gen-1 firmware zip + driver rar), `usb/USBCapture_firm_2607.zip` (modern
firmware), `Magewell_Capture_SDK_Linux_3.3.1.1515` headers + `libMWCapture.a`, Magewell product pages.
"Verified" = read from binaries/headers here; "inferred" = follows from evidence; "untested" = needs hardware.

## 1. Short answers

- **Raw capture possible?** Yes in principle on the analog-capable models, but harder than on PCIe:
  - **Modern USB Capture AIO** is the best USB target: same Xilinx **XC7A35T** FPGA and (inferred) the same
    ADV7842-class analog front end as the PCIe Pro Capture AIO, USB 3.0 ≈ PCIe Gen2 x1 bandwidth, and a
    user-space Linux SDK. But the stock-firmware route is weaker than PCIe doc 11: **no host-side I2C path was
    found** (the front-end programming logic moved from the host lib into the device's FX3 firmware), so the
    "free-running ADC" register tricks must be done by **patching device firmware** (flash is writable via the
    SDK, no authentication) or by a **custom FPGA bitstream**.
  - **Gen-1 (XI100XUSB-PRO / XI104XUSB)** has a unique advantage: the **FPGA bitstream is uploaded from a file
    on the host at every boot** by the driver (`Firmware/*.rbf`) — a custom bitstream requires no flash write
    at all, so it is zero-risk. The stock driver only ever outputs processed 8-bit video, so stock-driver raw
    capture is not plausible there; the front-end chip is unidentified (analog input set implies ADI
    graphics-digitizer class, inferred).
- **Manufacturer's driver usable?**
  - Gen-1: Windows-only WDM driver (`XIStream*`, DirectShow filters). No Linux driver. Gen-1 boxes *can* be
    re-flashed (by the vendor upgrade tool) to a **UVC "PnP" firmware** that is driver-free on
    Windows/Linux/Mac — but that path is compressed 8-bit only.
  - Modern: yes — official **user-space `libMWCapture` over libusb** (Linux/Windows, static lib in the SDK).
    No kernel driver at all; the same `MWCAP_*` API as PCIe. Modern devices are UVC for plug-and-play, and the
    SDK claims the vendor interface for pro formats (Y16, RG10/BG10, …).
- **Design shared with PCIe?** Modern USB shares heavily with Pro Capture: identical `.mwf`/`MWFH` firmware
  container, same flash-update API (unauthenticated), same custom-timing/status-image/EDID concepts, same
  FOURCC set (incl. `Y16`, `RG10`/`BG10`, `P210`), and the AIO/4K+ models use the **same XC7A35T bitstream
  format and IDCODE** as the PCIe cards. The "front-end ops" layer that lives in the closed PCIe lib
  (`ProCaptureLib_64.lib`, `house_keeping_thread_proc`) lives **inside the FX3 firmware** on modern USB
  (ThreadX thread `29:HouseKeeping`, status images `NoSignal.rle`/`Locking.rle`/`Unsupported.rle` served from
  device flash "MRFS"). Gen-1 shares essentially nothing with Pro Capture — it is the older XIStream
  architecture (Cypress FX3 + Altera FPGA + per-model WDM driver + DirectShow).
- **What must be different in the implementation?** See §7: USB bulk transfer scheduling instead of PCIe DMA
  + MSI; a USB register protocol instead of BAR0 MMIO (gen-1: 12-byte register packets, verified; modern: HID
  register get/set); front-end control via device-firmware patch instead of the I2C ioctl; framestore access
  via the MWUSB capture API instead of the slot-index DMA trick (needs verification); UVC interface
  coexistence. Everything analog (sync donor, custom timing, clamp/gain, 1.1 Vpp matching) carries over.

## 2. Device inventory

### Gen-1 USB family (2012–2016, "First Generation", driver V1.1.0.818 / fw 20160401)

USB VID **0x04B4 (Cypress)**, PIDs from the `.inf` files. All boxes are **USB 3.0**, metal boxes.

| Model | PID | Product (magewell.com) | Inputs | Analog? | Audio |
|---|---|---|---|---|---|
| XI100XUSB-PRO | 0x100A | USB Capture Pro (driver-free "USB3.0 Pro") | HDMI, DVI, VGA, YPbPr, S-Video, CVBS (+ SDI per 2013 announcement) | **yes, full set** | analog line-in + embedded |
| XI104XUSB | 0x104A | 2-channel HD box | DVI/HDMI/Component/VGA **or** CVBS ×4 | **yes** | analog audio |
| XI200XUSB | 0x200A | Dual DVI box | 2× DVI/HDMI/VGA/Component | VGA/Comp only | yes |
| XI006AUSB | 0xA006 | 6-channel SD box | CVBS ×6 | CVBS only (SD decoders) | analog audio |

Gen-1 specs say **"8-bit video processing"** — the stock pipeline keeps 8 bits.

### Modern USB family (USB Capture / Plus / Pro / AIO, fw 2.6.10411 of 2026-05)

`.mwf` container identical to PCIe (`MWFH`, ver 1, 241-byte header). Sections and parsed layout:
`usb/ALL_USB_MWF_LAYOUT.txt` (generated with `tools/parse_mwf.py` on the re machine).

| Product | ID | FPGA (IDCODE / Lattice header) | FX3 fw | Analog? | Audio |
|---|---|---|---|---|---|
| USB Capture HDMI | 0x206 | **Lattice LFE5UM-45F-8CABGA381** (Diamond 3.11) | yes | no | line-in (per MRFS strings) |
| USB Capture HDMI+ / SDI+ / SDI / DVI+ | 0x204/5/7/8 | (Lattice, per HDMI model pattern) | yes | no | line-in (HDMI+) |
| USB Capture AIO | 0x211 | **Xilinx XC7A35T** (`0x0362D093` — same as PCIe Pro Capture) | yes | **yes: DVI-I/HDMI 1.4a/VGA/Component/YC/CVBS** | analog L+R + embedded |
| USB Capture HDMI/SDI 4K+ | 0x209/0x210 | **Xilinx XC7A35T** | yes | no | line-in |
| USB Capture HDMI/SDI 4K Pro | 0x215/0x216 | Xilinx 7-series, IDCODE `0x04AC4093` (larger part) | **no FX3 section** (MRVB+MRFS only) | no | line-in |

AIO/4K+ models ship Xilinx 7-series bitstreams (uncompressed, unencrypted, parse with `tools/bitparse.py`);
the standard HDMI/SDI models are Lattice ECP5. AIO input set == PCIe Pro Capture AIO input set (+SDI via BNC).
All modern models are **UVC** driver-free devices (vendor page: "Support UVC; manual installation of driver
is not needed") with the SDK as the pro interface.

## 3. Gen-1 architecture (verified)

```
front-end chip ──► Altera FPGA (bitstream .rbf uploaded from host by driver at each boot!)
                         │  (passive-serial config; .rbf = padded 0xFF + 0x6A frames, Altera PS format)
                         ▼ GPIF-II 32-bit
                 Cypress EZ-USB FX3 (ARM926EJ-S, ThreadX G5.1.5.1, fw = .xfb image, also uploaded by driver)
                         │  USB 3.0 SuperSpeed, VID 04B4, custom PID
                         ▼
              XIStream WDM driver (.sys) ── DirectShow filters (XIStreamHDCapture.dll etc.)
```

- `.xfb` container (`XFB1` magic, 48-byte header): magic(4) / model name(16) / zeroes(4) / hw rev char @0x18
  / fw minor @0x1C / fw major @0x1E / payload length @0x20 / checksum @0x24 / const 0xB01C5943 @0x28 /
  unknown @0x2C / payload @0x30. All four model firmwares are **~identical 105 KB blobs** (≤76 bytes differ —
  model string + checksums). The "PnP" variants (774 KB, fw 2.3) contain the UVC application and appear to
  embed more data. Strings: ThreadX banner, threads `01_DMA / 02_SYSTEM / 03_PIB / 04_UIB / 05_LPP /
  21:XI…AppThread`; FX3 SDK uses "PIB" (GPIF-II) and "UIB" (USB) block names. Code section at 0x30 begins
  with MMIO init at 0xE0050000-class addresses — FX3 memory map confirmed (ITCM 0x0, 0x4000xxxx data refs).
- **Firmware loading**: FX3 boots from the driver (`XIStreamFirmware.dll`) — i.e. the device is a blank FX3
  boot ROM on the wire until the host uploads firmware, then the FPGA gets its `.rbf` from
  `…\Firmware\*.rbf` (verified: `.sys` string `Failed Config FPGA`; `XInstall.ini` installs the driver).
  **Replacing the FPGA design on gen-1 is a file edit on the host — no device flash involved.**
- **Register protocol** (decompiled, `usb/decompiles/sys104_out.c`):
  - write: 12-byte packet `{u32 hdr = 0x4000002|flags, u32 addr = reg & ~3, u32 value}`;
  - read: 8-byte packet `{u32 hdr = 1 | (seq&0xFF)<<0x12, u32 addr & ~3}`, response matched by sequence
    (strings `Request Register Write/Read Failed`, `Wait Register Read Timeout`). This is the USB equivalent
    of the PCIe BAR0 MMIO — the DLLs program everything through it.
- Dual firmware variants (vendor's own FUR pptx, in the gen-1 firmware zip): **"Driver Version"** (XIStream,
  extended properties, 6 colour spaces) ↔ **"PnP Version"** (driver-free UVC, Windows/Linux/Mac), with Bulk
  and ISO builds. Both switchable by firmware upgrade.
- Kernel driver stack per model: `XI*.sys` + `XIStreamFirmware.dll` (loader) + `XIStreamHDCapture.dll`
  (DirectShow source filter) + `XIStreamConfig.dll`. Gen-1 PCIe cards (XI100XE, XI102XE, …) use the same
  XIStream stack — gen-1 USB shares that generation's design, not Pro Capture's.

## 4. Modern architecture (verified)

```
front-end (AIO: ADV7842-class + SDI RX, inferred) ──► Xilinx XC7A35T / Lattice ECP5
        FPGA (bitstream from QSPI, MWFH "FPGA" section @ flash 0)
        also: MRFS flash region (Strings.txt, NoSignal/Locking/Unsupported .rle status images)
        also: FX3 image (MWFH "FX3" section @ flash 0x180000/0x280000)
                         ▼ GPIF
        Cypress FX3 (ARM926, ThreadX, C++): USB 3.0, UVC + vendor interfaces
                         ▼
        libMWCapture (user space, libusb) — same MWCAP_* API as PCIe SDK
```

- FX3 firmware (AIO, 298 KB) contains: ThreadX banner, threads `10:Playback / 20:Video / 29:HouseKeeping`,
  MRFS file names, input names `Analog / Digital / Computer`, "MAGEWELL USB Capture", and the FOURCC table
  `Y16 Y800 Y8 RG10 BG10 BGRA RGBA P210 P010 YV12 NV12 NV21 I420 I422 YUY2 UYVY RGB565 …` — the same output
  format vocabulary as the PCIe SDK (doc 11 §6). **The logic that is in `ProCaptureLib_64.lib` on PCIe lives
  in the FX3 firmware here** (housekeeping, status images, input sources).
- The 12-byte image header (`"CY" …`, code at +0x0C) precedes the ThreadX image.
- **Host interface** (`MWUSBCapture.h` + `MWUSBCaptureExtension.h`): HID-style extension registers
  `MWCAP_HID_*` get/set over USB control transfers, incl. `VIDEO_CUSTOM_TIMING(0x95)`,
  `VIDEO_SAMPLING_PHASE`, `STATUS_IMAGE_MODE(0xFC)`, `EDID`, audio volume nodes (LINE_IN among them), and
  **firmware flash access** (`FIRMWARE_STORAGE/ERASE/READ_ADDRESS/DATA/WIP` @0xF0–0xF4) — the latter is how
  `USBCaptureUpgrade.exe` writes the `.mwf` (its UI strings: erase/write/verify). **No authentication** —
  same property as the PCIe flash API (doc 05 §3).
- Video capture itself goes through the shared `MWCaptureVideoFrame*` API and bulk endpoints; output FOURCC,
  frame size and interval are settable (`MWUSBSetVideoOutputFOURCC/FrameSize/FrameInterval`).
- Scanned all objects of the Linux `libMWCapture.a` (USB base classes + bundled libusb): **no front-end chip
  strings, no I2C API** — front-end programming is device-side (FX3 fw), and no PCIe-style I2C diagnostic
  interface exists in the public USB API.

## 5. Design overlap with the PCIe Pro Capture

| Aspect | PCIe Pro Capture | Modern USB (esp. AIO) | Gen-1 USB |
|---|---|---|---|
| Firmware container | `.mwf` MWFH | **identical** MWFH | `.xfb` XFB1 |
| FPGA | XC7A35T (0x0362D093) | **same IDCODE** (AIO, 4K+) | Altera (Cyclone-class, PS .rbf) |
| Bitstream | QSPI, golden+update MultiBoot | QSPI, single FPGA slot (recovery via FX3 boot ROM, expected) | **host-uploaded file** |
| Front-end logic | closed host lib (`ProCaptureLib_64.lib`) | **in FX3 firmware** | in host DLLs + FX3 fw |
| Front-end chip | ADV7842 (verified) | AIO: inferred ADV7842-class (input set + FPGA match) | Pro: inferred ADI CP-class |
| Status images | PNGs in lib, DMA'd as placeholders | `*.rle` in device flash (MRFS), same three states | driver-side |
| Custom timing | `MWSetCustomVideoTiming` | **HID register 0x95** `MWCAP_HID_VIDEO_CUSTOM_TIMING` | driver properties |
| Flash update API | SDK/ioctl, unauthenticated | **MWUSB firmware HID regs**, unauthenticated | driver fw loader (host files) |
| Output FOURCCs | Y16, RGB10/BGR10, P210, … | same set (in FX3 fw + SDK) | 8-bit YUY2-class only |
| Capture API | kernel driver + V4L2 + SDK | user-space libusb SDK (+UVC) | WDM+DirectShow, Windows only |
| Bandwidth | PCIe Gen2 x1 ≈ 350–400 MB/s | USB 3.0 SS bulk ≈ 350–400 MB/s (FX3 GPIF-II 32-bit @100 MHz ceiling ≈ 400 MB/s) | same class |

## 6. Raw-capture feasibility

### Modern USB Capture AIO (recommended USB target)

What works out of the box (from headers/firmware, all verified):
- Y16/RGB10-class output FOURCCs over the SDK; explicit frame capture via the shared MWCAP API
  (frame-slot-index behaviour of the PCIe lib — doc 11 §5 — still to be verified in the USB path).
- Custom-timing HID register — the analog donor-timing mechanism of doc 11 routes A/B.
- `MWCAP_HID_STATUS_IMAGE_MODE` lets you switch off placeholder substitution.
- Full unauthenticated flash read/write (backup everything first, like doc 05).

What is missing vs PCIe and the two routes around it:
- **No host I2C access** (no equivalent of the private `GET/SET_I2C_REGISTER` ioctls). Route 1: **patch the
  FX3 firmware image** (the front-end register tables and the housekeeping/detection logic live there —
  start in `usb/decompiles/fxaio2_out.c`, 2290 functions) and write it back with the vendor update path.
  This is the direct analog of PCIe "route A" (patching the closed lib), except the patch target is device
  flash. Route 2: **custom FPGA bitstream** (XC7A35T, unencrypted bitstream; the QSPI is writable via the
  SDK; the FX3 is a standard Cypress part whose boot ROM falls back to a USB bootloader if its flash image
  is invalid — expected failsafe, untested).
- Free-run acceptance (sync-donor-free, doc 11 route A) depends on the FX3 housekeeping logic — needs RE of
  `fxaio2_out.c` (threads `29:HouseKeeping`, `20:Video`) or hardware tests.

Expected capability (if front-end is ADV7842-class, as inferred): 3 synchronous ADC channels at 10 bits
through the stock pipeline (same 4-byte framestore pixel argument as doc 11 §6, inferred), 40–64 MSPS within
USB 3.0 budget, 12-bit single-channel via the bit-reversal trick, custom-bitstream route for full 12-bit
gapless — same numbers as PCIe Gen2 x1. AIO has line-in audio (irrelevant for vhs-decode but present);
the analog jacks (Component/S-video/CVBS) provide 3 RF input networks like the PCIe bracket.

### Gen-1 (XI100XUSB-PRO best, XI104XUSB second)

- Stock-driver raw: **not plausible** — 8-bit processed pipeline, DirectShow formats, and the DLLs own the
  register protocol; nothing equivalent to Y16/raw FOURCCs exists in that generation.
- **Custom-bitstream route is the easiest of any Magewell platform**: the driver uploads
  `Firmware\XI100XUSB_PRO_REV_A.rbf` (Altera PS-format) from disk at every enumeration. A custom design is a
  file replacement (keep a copy of the original); flash is never touched; failure = unplug/replug with the
  original file. Front-end raw mode requires the Altera design to drive the ADI chip's I2C itself (pin map
  from the original .rbf/PCB). USB 3.0 via FX3 GPIF-II as the DMA engine (the FX3 slave-FIFO path is
  well-documented by Cypress, unlike the PCIe DMA which had to be RE'd).
- Unknowns: exact front-end part (XI100XUSB-PRO's VGA/YPbPr/YC/CVBS set implies an ADI graphics digitizer —
  teardown needed), the analog input network on the breakout, and whether the FX3 firmware image can stay
  stock while the FPGA streams raw samples (likely, since GPIF is generic — untested).
- XI104XUSB (VGA/Component + CVBS×4) and XI006AUSB (CVBS×6) use SD-decoder-class front ends for their
  composite inputs (gen-1 PCIe siblings shipped `XIStreamADV7180.dll`); decoder chips are fixed-function —
  raw ADC only via their VGA/Component path if a CP-class chip is fitted (unverified).

### Gen-1 PnP / modern UVC firmware

UVC mode is compressed/8-bit (driverless operation). Not useful for raw capture beyond convenience testing.
On modern devices the UVC interface coexists with the vendor interface; a libusb tool must claim the vendor
interface (and the SDK does this — `SetUSBCaptureFourcc` example exists for the UVC side).

## 7. What must be different vs the PCIe implementation

1. **Transport**: no BAR0 MMIO. Gen-1: register packets over USB control/bulk (12/8-byte format above).
   Modern: HID register get/set + bulk isochronous-ish video streaming through `libMWCapture`/libusb.
   `mwadc`-style tooling ports naturally — user-space libusb, no kernel driver needed on modern devices.
2. **Front-end control**: PCIe's I2C diagnostic ioctl does not exist. Modern front-end control happens in FX3
   firmware → raw-mode setup = firmware patch (tables/housekeeping logic in `fxaio2_out.c`) or custom
   bitstream. Gen-1 = custom bitstream (host-loaded).
3. **Detection/lock logic**: lives in device firmware (modern) instead of the host lib — donor-timing and
   free-run acceptance rules must be found there (`29:HouseKeeping`), not in a patchable host library.
4. **DMA/framestore**: PCIe partial-frame DMA + slot indices → USB bulk ring of frame buffers; gaplessness
   is a bandwidth-budget problem (USB 3.0 bulk ≈ same ~400 MB/s ceiling) but with 125 µs microframe
   scheduling; explicit-slot/placeholder-bypass equivalents need verification in the USB capture path.
5. **Firmware logistics**: gen-1 needs none (host files); modern needs one QSPI flash write via the SDK
   (with full-dump backup; FX3 boot ROM as failsafe — untested).
6. **Toolchain**: gen-1 = Altera Quartus for the FPGA; modern AIO/4K+ = Xilinx Vivado; modern HDMI/SDI
   standard models = Lattice Diamond (ECP5).
7. **UVC coexistence** (modern): vendor interface must be claimed via libusb; UVC streaming should be off.

## 8. Audio

- Gen-1: XI100XUSB-PRO / XI104XUSB / XI006AUSB all have analog audio in (product pages; `.sys` has
  `Reset Audio PLL`). Codec identity unknown (gen-1 PCIe used ADV7180-adjacent boards; PCIe Pro Capture
  uses WM8731/CL1026).
- Modern: `MWCAP_USB_AUDIO_*` nodes incl. LINE_IN; AIO has analog L+R; HDMI models list "Line In"
  (MRFS Strings.txt). Embedded HDMI audio everywhere. Codecs unidentified — same class as PCIe, inferred.
- For vhs-decode audio is not needed; analog audio ADCs are not usable for the RF channel anyway.

## 9. Open questions

| # | Question | How to resolve |
|---|---|---|
| U1 | Front-end chip on USB Capture AIO (ADV7842?) and gen-1 Pro | teardown / photos of the owner's unit; or find I2C init tables in `fxaio2_out.c` (AIO) — table formats not yet located in the FX3 image |
| U2 | Does the modern USB capture path honour explicit frame indices / skip status images (doc 11 §5 analog)? | trace `MWCaptureVideoFrame*` in `_0`/`MWCaptureBase.o` objects + hardware test |
| U3 | FX3 firmware's front-end register tables + free-run acceptance | RE `usb/decompiles/fxaio2_out.c` (HouseKeeping/Video threads) |
| U4 | Gen-1 register map (FPGA/FX3) incl. front-end I2C bridge | RE `sys104_out.c` callers of the register gateway + `hdcap_out.c` tables |
| U5 | Modern flash recovery (golden image? FX3 boot-ROM USB fallback) | dump flash via SDK; test bad-image behaviour |
| U6 | Whether UVC and vendor capture can run simultaneously on modern devices | hardware test |
| U7 | GPIF-II 32-bit @ 100 MHz ceiling actually achieved by stock FX3 fw (≈400 MB/s vs PCIe's ~400 MB/s) | benchmark MWUSB capture at 2048×2160 RGB10 |

## 10. Artifacts

- `usb/firmware/` — gen-1 `.xfb` firmware images (extracted from the 20160401 zip)
- `usb/driver/` — gen-1 Windows driver tree (extracted from the rar with the official unrar; 7-Zip cannot
  decode this rar's method)
- `usb/USBCapture_firm_2607.zip` — modern firmware (user-provided)
- `usb/ALL_USB_MWF_LAYOUT.txt` — parsed MWFH layout of all 10 modern firmwares
- `usb/decompiles/` — Ghidra 12.2 decompiles from the `re` machine:
  `fxaio2_out.c` (modern AIO FX3 fw, 2290 fns), `fw104_out.c`/`fw104b_out.c` (gen-1 XI104XUSB FX3 fw),
  `sys104_out.c` (XI104XUSB.sys x64), `prosys_out.c` (XI100XUSB_Pro.sys x64),
  `hdcap_out.c` (XIStreamHDCapture.dll)
- re machine `~/usb/`: extracted MWF sections (`data/`), Ghidra project `ghusb/`, per-run logs,
  `SetEntry.java` / `FindARMFuncs.java` (ARM raw-import helpers; entry gen-1 = payload base 0x0,
  modern FX3 = base 0x0 entry 0xC)
