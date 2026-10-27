# mwadc

Windows test tool for raw ADC capture through the stock Magewell Pro Capture HDMI driver: ADV7842 and
FPGA register access via the driver's hidden KS properties, HDMI-donor / prime-and-hold / donor-free
experiments, explicit-slot capture, and offline analysis.

Documentation, test plan and next steps: [`../docs/12-test-tooling-and-next-steps.md`](../docs/12-test-tooling-and-next-steps.md).

```
scripts\build.cmd                 # Windows: builds dist\mwadc.exe, stages LibMWCapture.dll
dist\mwadc.exe list
dist\mwadc.exe probe              # read-only bring-up
scripts/check.sh                  # macOS/Linux: Windows type-check + unit tests
cargo run -- plan 40M 64M         # any OS
cargo run -- analyze <session>    # any OS
```
