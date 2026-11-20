# mwadc

Raw ADC capture with the Magewell Pro Capture HDMI on its stock Windows driver: ADV7842 and FPGA register access through
the driver's hidden KS properties, the capture sequence (no external sync), explicit-slot frame reads, and export for
vhs-decode. Documentation: [`../docs/12-mwadc.md`](../docs/12-mwadc.md).

```
scripts\build.cmd                         # Windows: builds dist\mwadc.exe, stages LibMWCapture.dll
dist\mwadc.exe list
dist\mwadc.exe -b 0 probe                 # read-only survey
dist\mwadc.exe -b 0 capture --seconds 10  # capture, then restore the card
dist\mwadc.exe export <session>           # per-channel .s16 (any OS)
scripts/check.sh                          # macOS/Linux: Windows type-check + unit tests
```
