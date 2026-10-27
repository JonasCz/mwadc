# tools

Small analysis helpers (Python 3, stdlib only). Run with `python3 -I`.

- `parse_mwf.py <file.mwf> [outdir] [extract]` — parse the `MWFH` container: info header + section table
  (name, flash destination offset, length, checksum, file offset). With `extract`, writes each section to `outdir`.
- `bitparse.py <bitstream.bin>` — find the Xilinx 7-series sync word and walk the configuration packets
  (IDCODE, COR0/1, CMD, WBSTAR, …).
- `bootdec.py <boot2.bin>` — decode a 32-byte MultiBoot header (WBSTAR + IPROG).

`re/` — closed-driver reverse engineering (see `docs/11-stock-driver-raw-capture.md` §10):
- `DecompAll.java` — Ghidra headless post-script: decompile every function to one C file
  (`analyzeHeadless <proj> <name> -import ProCaptureLib_64.lib -scriptPath tools/re -postScript DecompAll.java out.c`).
- `fn.sh <out.c> <func>…` — print the named functions from that file.
- `i2c_writes.py <out.c> <lo> <hi>` — list constant-address ADV7842 I2C reads/writes per function.
- `adv7842_regtable.py <lib> [section off len]` — dump a `g_regItems*` (addr, reg, value) init table.
- `ks_property_sets.py <MWProCapture.sys>` — list KS property sets/items of the Windows driver (doc 11 §11).

Planned:
- `mw_flash.py` — backup / verify / write the QSPI flash through the Magewell ioctls (`'X'` 10–13) on `/dev/videoN`.
- `adv7842_i2c.py` — ADV7842 register access through `MWCAP_IOCTL_GET/SET_I2C_REGISTER_ID` (0xC0125016 /
  0x40125017, 8-bit device addresses), with a free-run helper and the doc-11 recipes.
- `mw_rawgrab.c` — SDK capture loop that reads framestore slots by explicit index (no status-image substitution).
