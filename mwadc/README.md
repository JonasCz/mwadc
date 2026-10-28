# mwadc

Windows test tool for raw ADC capture through the stock Magewell Pro Capture HDMI driver: ADV7842 and
FPGA register access via the driver's hidden KS properties, HDMI-donor / prime-and-hold / donor-free
experiments, explicit-slot capture, and offline analysis.

Documentation, test plan and next steps: [`../docs/12-test-tooling-and-next-steps.md`](../docs/12-test-tooling-and-next-steps.md).

```
scripts\build.cmd                 # Windows: builds dist\mwadc.exe, stages LibMWCapture.dll
dist\mwadc.exe list
dist\mwadc.exe probe              # read-only bring-up
dist\mwadc.exe i2c-scan           # read-only: free I2C addresses (docs/11 §19)
dist\mwadc.exe map-alias test     # route E RAM test, puts everything back
scripts/check.sh                  # macOS/Linux: Windows type-check + unit tests
cargo run -- plan 40M 64M         # any OS
cargo run -- analyze <session>    # any OS
```
