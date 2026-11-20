# mwadc

Raw ADC capture with the Magewell Pro Capture HDMI on its stock Windows driver: ADV7842 and FPGA register access through
the driver's hidden KS properties, the capture sequence (no external sync), explicit-slot frame reads, and export for
vhs-decode. Documentation: [`../docs/12-mwadc.md`](../docs/12-mwadc.md); front-end measurements:
[`../docs/14-front-end-gain.md`](../docs/14-front-end-gain.md).

| Crate | Output |
|---|---|
| `core/` (`mwadc-core`) | library: recipe, `CaptureConfig`, `Device` (open/arm/restore), threaded `Stream`, calibration |
| `cli/` (`mwadc`) | `mwadc.exe` |
| `ffi/` (`mwadc-ffi`) | `mwadc_ffi.dll` + `ffi/include/mwadc.h` (C API, used by MISRC-GUI); `ffi/tests/c_smoke.c` hardware smoke test |

```
scripts\build.cmd                         # Windows: builds dist\mwadc.exe, stages LibMWCapture.dll
dist\mwadc.exe list
dist\mwadc.exe -b 0 probe                 # read-only survey
dist\mwadc.exe -b 0 calibrate             # silent inputs: store per-input offsets/gains
dist\mwadc.exe -b 0 capture --seconds 10  # capture, then restore the card (-o key=value: mwadc options)
dist\mwadc.exe export <session>           # per-channel .s16 (any OS)
scripts/check.sh                          # macOS/Linux: Windows type-check + unit tests
```
