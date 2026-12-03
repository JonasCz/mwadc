# 11 — Raw ADC capture through the stock Magewell driver and firmware

How raw ADV7842 samples are captured with Magewell's own signed driver and bitstream, no patch and no external signal.
`mwadc` (doc 12) implements exactly this sequence; the analog side (clamp, usable swing) is doc 13.

Sources: Ghidra decompilation of `ProCaptureLib_64.lib` (Linux driver 1.3.4458) and `MWProCapture.sys` (Windows
1.3.0.4323), SDK 3.3.1 headers, ADI UG-214/UG-206. Verified on two Pro Capture HDMI cards (product 0x104 rev A, firmware
0x10022) with Windows driver 1.3.0.4076, 2026-11-19/20.

## 1. Summary

| | |
|---|---|
| Channels | 3 (ADC0/1/2, sampled on the same clock edge) in RG10, or ADC0 alone in Y16 |
| Resolution | 10 bits on ADC0; ADC1/ADC2 effectively 9 bits (§5) |
| Sample rate | 12.8–166 MSPS; 3 channels up to ~100 MSPS (PCIe), 1 channel up to 160 MSPS (driver limit 166) |
| Continuity | gapless: every sample of every line and frame |
| Frame size | up to 2048 × 2048 samples (16.8 MB in RG10); 8 framestore slots in the card's 256 MB |
| Needs | nothing connected but the signal; works from a normal (non-admin) process |

The data path: ADV7842 component processor (CP) in forced free-run → 36-bit bus → FPGA framestore (4 bytes per
sample point) → DMA through the colour matrix (identity when input and output colour formats match) → host.

## 2. What the driver does on its own (verified in the decompile)

**Inputs.** The front-end is chosen by the product ID the FPGA reports (BAR0+8 = 0x104 → HDMI front-end). It offers
HDMI, Component, Y/C and CVBS, not VGA. Component routes Y/Pr/Pb (Ain4/5/6) to ADC0/1/2, CVBS (Ain11) to ADC0,
S-video Y/C (Ain10/Ain12) to ADC0/ADC2. Which ADC can reach which pin: doc 13 §2.

**ADV7842 setup.** All maps at the ADI default addresses (IO 0x40, CP 0x44, AFE 0x4C, SDP 0x90, EDID 0x6C, HDMI
0x68, …). `OP_FORMAT_SEL` = 0x42: 36-bit 4:4:4 SDR, all 12 bits per channel reach the FPGA. On a sync change the lib
rewrites PLL_DIV (IO 0x16/0x17, = cxTotal of the matched timing), CP 0x8F/0x90, 0xAB/0xAC, 0x91, 0xC3, 0xC8. It never
writes CP 0xBF (free-run), CP 0xBD (DPP bypass), AFE 0x05 (AA filters), the manual clamp values, the CP offsets or IO
0x30, so those stay as we set them.

**Signal detection (Component).** Every 50–100 ms `_GetCPSignalStatus` reads six CP-map registers at 0x44 (read errors
count as "no signal"):

| CP reg | Used as |
|---|---|
| 0xB1 | bit 7 `CH1_STDI_DVALID` (must be 1); bit 6 interlaced |
| 0xB5 | bit 7 must be 1; HS/VS polarity; sync type |
| 0xB8, 0xB9 | `CH1_FCL`: frame duration = 13-bit value × 256 crystal clocks |
| 0xB3, 0xB4 | VS line count; frame line count − 1 (11 bits) |

The measured timing must then match a built-in table timing or a stored **custom timing** (same sync type and interlace,
line counts ±1, frame duration within a threshold, cxTotal < 4096, x + cx ≤ cxTotal, cxTotal × lines / duration
< 166 MHz). Result: UNSUPPORTED (no match), else LOCKING or LOCKED (IO 0x42[2]). **LOCKING is enough**: the
housekeeping thread then runs `StartInput`, which programs the FPGA input writer with the timing's window and sets
PLL_DIV = cxTotal.

STDI only measures sync arriving on a sync pin; the CP's own free-run generator cannot be routed to it. With nothing
connected the driver therefore never sees a signal — hence the trick in §3.

**What triggers a re-detection (decompile of 4458, 2026-12-02).** Every path ends in the same `_DetectSignalStatus`.
A real sync on an input cannot reach it while armed through any of them.

- **The 50–100 ms poll.** `adv7842_HouseKeepingHandler` calls `_DetectSignalStatus` directly.
- **The ADV7842 interrupt** (front-end interrupt type 2, `_ADV7842InterruptSyncHandler`):
  - It reads IO 0x84. If that is non-zero, it clears it (IO 0x85) and runs `_DetectSignalStatus`.
  - It also services the HDMI and CEC groups (IO 0x51–0x53, 0x60–0x67, 0x7A–0x80).
  - The interrupts that a sync on an analog input would raise are SSPD, STDI-valid and CP lock/unlock. They sit in the
    IO 0x42–0x46 group: 0x42 raw, 0x43 status, 0x44 clear, 0x46 mask. Mainline Linux enables them with
    `io_write(sd, 0x46, 0x9c)`.
  - The Magewell lib never enables them. The init table `g_regItemsInit` (`tools/re/adv7842_regtable.py`) unmasks only
    IO 0x55 = 0x01, 0x64 = 0xFF, 0x69 = 0x01, 0x7D = 0xFF, 0x82 = 0x01 and 0x87 = 0x28, with IO 0x40 = 0xE1 as the
    INT1 configuration. No code writes IO 0x45 or 0x46. The masks therefore stay at their reset value, assumed to be 0
    (not checked in UG-206).
  - What the 0x83–0x87 group's bits 3 and 5 are is not known. Mainline does not use that group.
- **The FPGA sync meter** (type 3) also runs `_DetectSignalStatus`. `_GetCPSignalStatus` uses the meter's measurement
  only for VGA (input type 2). Component (type 8) passes 0 and always reads STDI.
- **The FPGA video activity detector** (type 4, `_VADInterruptSyncHandler`) only adjusts the horizontal start and the
  sampling phase. With a custom timing active it leaves the start at −1 (unchanged).

**What `_DetectSignalStatus` touches on the real chip (Component).**
- The STDI reads at 0x44 return the fake bytes while armed (§3).
- The only real register it reads is IO 0x42[2] (`CP_LOCK_RAW`). That bit decides LOCKING vs LOCKED, and it is read
  only once the timing has matched.
- On a sync-info change it writes AFE 0x15 = 0x45 / 0x4F (sync stripper, real chip) and CP 0xC8 (EDID RAM while
  armed). With the fake bytes constant, the sync info does not change.
- `xi_front_end_SetVideoSignalStatus` counts the capture settings as changed from `state > 1`, which is true for both
  LOCKING and LOCKED. So a LOCKING → LOCKED flip alone should not change the capture settings. Whether StartInput
  reruns on it was not traced.

So a sync-like signal on Ain4 (e.g. a deck changing mode) has no interrupt path into the driver. Masking the ADV7842
interrupts would change nothing. The Windows lib (4323/4437) is assumed to be the same core; its init table has not
been checked.

**Reading frames.** If the capture call gets an explicit framestore slot index (0 … slots−1) instead of the
"newest/next" constants, the lib never substitutes its "No signal / Locking" placeholder images and copies the slot as
the FPGA wrote it. `mwadc` reads every slot in order and checks the device timestamps for skipped or torn frames.

**Window and continuity.** The FPGA writer stores [x, x+cx) × [y, y+cy) of the CP's output, at 1-pixel granularity on
this card. Gapless capture needs x = y = 0, cx = cxTotal = CP line length, cy = CP lines, and `DATA_BLANK_EN = 0`
so blanking carries real samples. The frame geometry comes only from `StartInput` (i.e. from detection); a
never-primed driver holds a 720 × 480 default, which the custom timing replaces (smaller geometries like that work
too, they only cost more wake-ups per second).

## 3. The capture sequence (route "alias", verified)

11 of the 12 ADV7842 maps have a programmable I2C address (IO 0xF1–0xFE); the IO map stays at 0x40. The EDID map is
256 bytes of plain RAM. Moving the real CP away and putting the EDID RAM at 0x44 lets us write the six bytes the lib
reads.

1. Select Component through the SDK (input scan off; SDK input colour = output colour, full range). The lib sets the
   ADV7842 up for Component.
2. Apply the raw recipe to the real CP while it is still at 0x44 (doc 12 §3): ADC routing, graphics mode, free-run
   (`CP_FORCE_FREERUN`, `CH1_FR_LL`, line count), PLL_DIV = line width, `DATA_BLANK_EN = 0`, DPP bypass, AA filters
   off, manual gain 1.0, CP offsets, analog clamp on/off, and `INTERLACED` (CP 0x91[6]) = 0. With a real signal on
   a Component jack (e.g. composite on Y, sync on green) the lib detects it in step 1 (PAL: 864 × 625, 25 Hz) and
   sets `INTERLACED`; the free-running CP then produces fields and the FPGA input writer never completes a
   progressive frame: no frames at all, the card looks armed and locked (found 2026-11-20 with a DVD player on Y).
3. IO 0xFD = 0x46 (CP map moves), then IO 0xFA = 0x44 (EDID map onto the CP's old address). Order matters: two maps
   must never share an address. This I2C path reports no NACKs, so a free address cannot be probed; 0x46 is no ADV7842
   default and worked.
4. Write a fake stable progressive HS/VS signal into the EDID RAM at 0x44 (B1, B3, B4, B5, B8, B9), with the real line
   count and the real frame rate. CH1_FCL has 13 bits, so frames longer than 73 ms (≤ 13.7 Hz) are reported as 14 Hz;
   the lib uses the duration only for timing matching, while the FPGA follows the real CP syncs.
5. The driver sees the signal within ~0.1 s, but first matches a built-in table timing (e.g. 636 × 477 at y = 3 for
   480 lines), which would lose samples. So: store a custom timing x = y = 0, cx = cxTotal = width, cy = lines with
   `MWSetCustomVideoTimings` (the single-timing call stores nothing and fails without a signal), blank the fake signal
   (B1 = 0) until the driver drops it, and rewrite it. The driver re-detects and locks with the full window.
6. Check the reported window (width × lines at (0,0)), capture by slot index.
7. Afterwards: maps back (EDID first), the original 256 EDID bytes written back to the EDID RAM at 0x6C (and read
   back), our custom timing removed, analog clamp on, the original input and input scan re-selected (the lib
   re-initialises the ADV7842).

The lib's own CP writes after step 3 land in EDID RAM, away from the fake bytes, so the real CP keeps our clock. The
EDID RAM is what the HDMI port serves to a source over DDC, so these writes corrupt it: the bytes touched are
0x8F–0x91, 0xAB, 0xAC, 0xC3, 0xC8 (the driver) and 0xB1, 0xB3–0xB5, 0xB8, 0xB9 (our fake STDI), all in the CEA
extension block. Re-selecting the input does **not** rewrite the EDID: measured 2026-11-29 on a card with earlier
captures, the EDID before and after a capture by a build without the EDID restore was identical and already carried
capture values in the touched bytes (e.g. 0xC3 = 0x39, the lib's graphics coast value; the extension block checksum
is wrong). A reboot reloads a clean EDID (checked 2026-12-01: both cards valid, byte-identical, after a reboot and
captures with the restoring build). The original values of the touched bytes on the Pro Capture HDMI: 0x8F–0x91 =
1F 20 21 (SVDs 31–33), 0xAB/0xAC = 01 41 (HDMI VSDB), 0xB1 = 80, 0xB3–0xB5 = 71 38 2D, 0xB8/0xB9 = 2C 45 (the
1080p DTD), 0xC3 = 0xC8 = 00. mwadc saves and restores whatever it finds at arm time, so an EDID an older mwadc
corrupted stays corrupted until the next reboot.

**Crash recovery.** Before step 1, `arm` saves the original input, input scan and EDID RAM to a state file,
`%APPDATA%\mwadc\state-<serial>-ch<channel>.json` (written via a temp
file and a rename); a clean restore deletes it. After a crash or kill, the next `arm` or `mwadc-utils reset` decides from
the hardware alone whether the card is still in capture mode (IO 0xFD/0xFA not at their defaults):

- maps at their defaults: any state file is stale (e.g. after a reboot or power loss) and is deleted, nothing else;
- maps moved and the file is for this serial and channel, from this boot (boot time = now − uptime, ±30 s), and the
  EDID RAM (still at 0x44) equals the saved EDID outside the touched bytes: restore with the saved input, scan and
  EDID;
- maps moved otherwise (no file, another boot, another card, EDID differs): the old behaviour, the current input
  (the carrier) re-selected and the EDID left as it is, with a warning "original input/EDID unknown".

**Not possible this way:** HDMI (its detection reads the IO map, which cannot move) and CVBS/Y-C (detection reads the
SDP map and then uses a fixed 720 × 480/576 timing; the CP path is not selected).

## 4. Clock, frame size, rates (measured)

Free-run: line rate = 28.63636 MHz / `CH1_FR_LL`, sample rate = PLL_DIV × line rate, PLL_DIV = line width (gapless).
`mwadc` picks the widest line ≤ 2048 that gives the requested rate exactly (within the crystal grid), e.g.:

| Rate | Window | Frame rate | Notes |
|---|---|---|---|
| 40.000 MSPS | 2024 × 2048 (CH1_FR_LL 1449) | 9.65 Hz | 2024 = 23 × 88: exact on the 88/63 grid |
| 160.000 MSPS | 1760 × 2048 (315) | 44.4 Hz | Y16 |

Throughput on PCIe Gen2 ×1, 2048 × 2048 frames, all gapless (tone phase across frame boundaries 0 ± 2 samples, in-line
spacing ratio 1.00):

| Format | Rate | MB/s | Result |
|---|---|---|---|
| RG10 (3 ch) | 40 / 60 / 80 / 100 MSPS | 160 / 239 / 316 / 389 | no frames skipped |
| RG10 (3 ch) | 120 MSPS | ~409 | frames skipped and torn: PCIe limit |
| Y16 (ADC0) | 100 / 140 / 160 MSPS | 198 / 279 / 319 | no frames skipped |

Read time per frame (2026-11-30, 1936–2048 × 2048 frames, pinned buffers): the card delivers at most **~411 MB/s**
and at most **~186 M samples/s**, whichever binds first. So 1- and 2-byte formats are pixel-rate bound and 8-bit
luma (`GREY`) reads exactly as fast as Y16; only 3- and 4-byte formats are byte bound. Share of the frame period
spent reading:

| Format | Rate | Read / period | Result (15–60 s) |
|---|---|---|---|
| RG10 (3 ch) | 80 MSPS | 78 % | clean |
| RG10 (3 ch) | 100 MSPS | 97 % | clean (60 s, other load on the PC) |
| RG10 (3 ch) | 120 MSPS | 117 % | 8 frames lost + a run of torn frames about every 1.8 s |
| RGB24 (3 ch, 8 bit) | 120 MSPS | 88 % | clean |
| Y16 / GREY (ADC0) | 160 MSPS | 86 % / 86 % | clean |

Stall tolerance: the framestore's 8 slots absorb a reader stall of up to ~7 frame periods, but the reader only
catches up by (period − read time) per frame. Injected stalls in the DMA loop (20 s each):

| Rate, format | Catch-up per frame | Stall, every | Result |
|---|---|---|---|
| 100 MSPS RG10 | 1.1 ms | 100 ms / 100 frames (4 s) | clean, up to 3 behind |
| 100 MSPS RG10 | 1.1 ms | 200 ms / 100 frames | 8 frames lost per second stall: 190 frames to recover, so stalls stack |
| 100 MSPS RG10 | 1.1 ms | 300 ms / 100 frames | 8 frames lost per stall (> 7 periods) |
| 80 MSPS RG10 | 11 ms | 300 ms / 50 frames | clean, up to 6 behind (recovers in ~28 frames) |
| 120 MSPS RGB24 | 4.3 ms | 200 ms / 100 frames | clean, up to 6 behind |

At 100 MSPS RG10 one hiccup of ≤ ~250 ms is survivable, but the reader then needs ~10 s to recover, and a second
hiccup in that time loses 8 frames. A single 8-frame loss with a run of torn frames is the signature of a reader
that fell a full framestore behind.

The stall budget itself is fixed by the framestore, not by the format: 7 frame periods (8 slots, one being written)
of at most 2048 × 2048 samples, i.e. ≈ 29 M samples: ≈ 0.73 s at 40 MSPS, 0.35 s at 80, 0.28 s at 100, 0.16 s at
160. A 300 ms stall loses 8 frames at 100 MSPS in every format (Y16 at 54 %, RGB24 at 73 % alike) and none at 80
MSPS. The format's headroom only sets how fast the reader recovers afterwards. One input on ADC0 in Y16 instead of
RG10: 43 % instead of 78 % of the period at 80 MSPS, 54 % instead of 97 % at 100 MSPS.

**Queued reads (tried 2026-11-30, not merged; working version in
`docs/data/2026-11-30_queued-reads.patch`).** Several `MWCaptureVideoFrameToVirtualAddressEx` calls may be in flight
at once: each returns within ~1 ms and the driver runs them back to back. What was learnt:

- **Completion status.** `MWGetVideoCaptureStatus` returns each finished request once, in issue order, with the
  `pvContext` passed to the capture call (`frame_completed` = 1); the record is consumed by reading it. While a request
  is still running, every call returns that request's live status (`frame_completed` = 0, its context) without
  consuming anything (10 000 such reads in 120 ms). Context 0 = nothing in flight. One event can stand for several
  completions.
- **Only complete slots can be queued**, and a request reads whatever the slot holds when its transfer starts. The
  queue removes the gaps between transfers; it adds no buffering and cannot ask for frames not yet written.
- **Pitfalls, all hit:** (1) the slot's frame info must not be read when the thread gets round to the completion: after
  a stall the card has rewritten the slot by then, which looks like a torn frame with a wrong timestamp, and the frames
  after it look out of order. The frame a request reads is the one in the slot when it was issued; it is torn only if
  the card began rewriting the slot before the transfer could have ended (`MWGetDeviceTime` gives the card's clock, the
  one the frame timestamps use). (2) Slot numbers wrap: a reader a whole framestore behind looks nearly caught up, so
  the backlog has to come from the timestamps. (3) The oldest buffered slot is the next one the card overwrites:
  request it only if its transfer, behind the ones in flight, ends before the card gets there; otherwise skip it (a
  clean loss instead of a torn or out-of-order frame). (4) Transfer times measured from completions the thread saw late
  are meaningless and must not feed the estimate.
- **Result** (20 s, stalls injected in the DMA thread, final version against the one-request loop):

| Rate, format | Stall, every | Queued | One request at a time |
|---|---|---|---|
| 80 MSPS Y16 | 300 ms / 20 frames | clean | clean |
| 80 MSPS RG10 | 300 ms / 50 frames | clean | clean |
| 100 MSPS RG10 | 200 ms / 100 frames | clean | 16 lost |
| 100 MSPS RG10 | 300 ms / 100 frames | 10 lost | 32 lost |
| 100 MSPS Y16 | 250 ms / 30 frames | clean | – |
| 160 MSPS Y16 | 140 ms / 30 frames | 22 lost | – |

  A real gain only near the PCIe limit (RG10 at 100 MSPS), for considerably more, and more delicate, code.

**Driver-tracked queue (`MWCAP_VIDEO_FRAME_ID_NEXT_BUFFERED`, tried 2026-12-01): unusable while armed.** The special
frame IDs (−1 newest buffered, −2 newest buffering, −3 next buffered, −4 next buffering) are resolved by the
driver's worker thread when it starts the request (`_GetCaptureFrameID`): for −3 it waits in the kernel until a frame
newer than the last one it served for this stream is complete, then reads the newest one, and reports the slot in the
completion's `iFrame`. Queued −3 requests would therefore ask for frames that do not exist yet, which would extend the
stall budget by the queue depth, without any slot prediction. But for every special ID `_vpp_begin_get_frame`
substitutes the driver's placeholder image unless the signal state is LOCKED, and armed the state is always LOCKING:
LOCKED needs ADV7842 IO 0x42[2] (`CP_LOCK_RAW`), and in forced free-run the CP locks to no sync (IO 0x42 = 0x88:
unlocked, bit 3 set). Measured (`core/examples/fmtprobe.rs`, mode `nextq`, 80 MSPS RG10): queued −3 requests complete
in order, one per frame, with `iFrame` = consecutive slots (243 frames in 12 s, none lost, slot steps and timestamps
agree); the data is the same constant image on every read (e.g. first word 0xFFCFF3FC), not the slot's contents
(explicit read of the same slot: 0xDC2749EC…). The IO map cannot move (doc 07 §3), so LOCKED cannot be faked the way
STDI is.

**Overflow handling (2026-12-01, in `core/src/win/stream.rs`).** A simpler queue (request context as ID, the slot's
frame start recorded when the request is issued) brought **nothing at depth 2–4**: while behind, frames arrive every
39.5 ms at 100 MSPS RG10 (period 40.55 ms) at every depth. With the MMCSS-boosted DMA thread the card already reads
back to back without a queue; the transfer itself is the limit, and a queued read shrinks the window of slots that can
still be read whole (depth 2 lost 16 frames where depth 1 was clean). The queue was removed. What the earlier patch
gained came from how it handled an overflowing framestore; two simple rules in the one-request loop give most of it:

1. The backlog is counted from timestamps (newest frame start − start of the last frame requested), not from slot
   numbers, which wrap: a reader 8+ frames behind looked caught up and lost a whole framestore (8 frames) at once.
2. Only the newest `slots − 2` frames are requested; older ones are skipped. A frame k slots older than the newest
   starts being rewritten at the earliest (slots − 1 − k) periods from now, and a read takes up to a period, so the
   older ones would come back torn and waste a whole read on a lost frame.

Which frame a read returned, and whether it is whole: the slot's frame start is read just before the request and
again after the completion. The card's frame start of a slot changes as soon as it begins rewriting it (`fmtprobe …
startcheck`: in 3000 samples the slot being written always carried a newer frame start than the newest complete one),
so equal values mean the buffer holds exactly that frame. Further guards: frames are delivered only with a frame start
later than the previous one (never twice or out of order); a request's completion is accepted only with its own
context (unique per stream, so a record left over from an earlier stream is ignored); the slot being written is never
requested; a buffer whose request did not complete is leaked, never reused. Right after a frame completes the driver
briefly reports that slot as both "buffered" and "buffering" (`MWGetVideoBufferInfo`); the reader, woken by the
frame notification, sees this often, so "being written" means buffering ≠ buffered.

Result (20 s, injected DMA-thread stalls, `fmtprobe … core 20 <stall ms> <every>`; its sink checks independently
that sequence numbers and frame starts increase and that the reported gaps match the timestamps: 0 violations in all
runs):

| Rate, format | Stall, every | New | Old loop | Old queued patch |
|---|---|---|---|---|
| 80 MSPS RG10 | 300 ms / 50 frames | clean | clean | clean |
| 100 MSPS RG10 | 200 ms / 100 | 9 lost | 16 | clean |
| 100 MSPS RG10 | 300 ms / 100 | 17 | 32 | 10 |
| 100 MSPS RG10 | 250 ms / 50 | 41 | 56 (20 torn) | – |
| 100 MSPS Y16 | 250 ms / 30 | clean | – | clean |
| 160 MSPS Y16 | 140 ms / 30 | 69 | 208 (20 torn) | 22 |

No torn frames in any new run; without stalls 20 s at 100 MSPS RG10 and 160 MSPS Y16 are clean, and the CLI captured
10 s at 100 MSPS (two inputs) with nothing lost. The stall budget is unchanged (~7 periods); what improves is the
loss when it is exceeded (1–3 frames instead of 8) and that nothing torn is delivered. Residual risk: the driver sets
a slot's frame start in its interrupt handler, so for the interrupt latency after the card begins rewriting a slot the old value
still shows; a torn read could go unnoticed only if that rewrite began before the read ended, which rule 2 rules out
unless a read takes longer than a frame period plus the rest of the current one.

Line rates of 19.5–91 kHz were used; the CP's HS range is assumed to be 10–110 kHz. 2048 lines is the most the fake
STDI can report (11 bits), 2048 samples per line the most the lib accepts for a gapless window (cx = cxTotal ≤ 2048).
A 2048 × 2048 RG10 frame is 16.8 MB; 8 slots fit easily in the 256 MB on-board memory.

## 5. Sample format (measured)

- **RG10:** one little-endian 32-bit word per sample instant, 2:10:10:10, bits 31:30 always 1, packed R:G:B =
  ADC2:ADC0:ADC1: ADC0 in bits 10–19, ADC1 in 0–9, ADC2 in 20–29 (mux sweep). ADC0 uses every code. ADC1/ADC2 arrive with 2× scale and their lowest bit always 0
  (with CP gain 0x100 or 0x080 alike), so they carry 9 bits; where the bit is lost is open (doc 09).
- **Y16:** ADC0 only, 10 bits MSB-aligned in 16 (low 6 bits 0).
- **8-bit formats** (2026-11-30, `core/examples/fmtprobe.rs`: the same framestore slot read in RG10/Y16 and in the
  8-bit format, compared sample by sample, 14 M samples per channel at CP gain 3.9): `RGB ` (RGB24), `BGR ` (BGR24),
  `RGBA`, `BGRA`, `GREY`, `Y800` and `Y8  ` are all accepted. Every 8-bit sample is exactly its own 10-bit code >> 2:
  plain truncation, no rounding, no dither, no mixing between channels, no filtering along the line. ADC1/ADC2 are
  truncated from their 9-bit values. Byte order: `RGB ` = ADC1, ADC0, ADC2; `BGR ` = ADC2, ADC0, ADC1. The luma
  formats carry ADC0 when armed for Y16 (YUV601 input colour). `IYU2` returns garbage. mwadc uses RGB24 for two or
  three inputs at 8 bits (`--bit-depth 8`, `format=rgb24`): up to 120 MSPS.
- **CP offsets** (CP 0x77–0x7A) only take effect when all four bytes are written in one transfer. In graphics mode
  with CSC pass-through the output otherwise sits at black = code 0 and AC signals lose their negative half. A = 0x200,
  B = C = 0x300 put all channels near mid-scale (A adds as is; B/C are centred on 0x200 and move in 2-code steps).
- The stock firmware keeps 10 of the ADV7842's 12 bits. A 12-bit trick for one channel (same input on two ADCs at
  gains ×1 and ×0.25, recombined in software) is possible in principle but untested; with ~10.2 effective bits at
  27 MHz the gain is small. All 12 bits would need a custom FPGA bitstream.

Noise floor (open input): 1.4 codes rms; no single-sample outliers in 800 k samples at 40 MSPS.

## 6. Linux

The Linux driver is the same core (the decompiled lib). The I2C path is the private ioctl pair
`GET/SET_I2C_REGISTER` (`0xC0125016` / `0x40125017`, doc 07), the SDK calls are the same, so the sequence of §3 applies
unchanged. `mwadc` is Windows-only so far.

## 7. Reproducing the analysis

Tools in `tools/re/` (see `tools/README.md`): Ghidra 12.2 headless (`DecompAll.java`), then `adv7842_regtable.py` for
the ADV7842 init table, `i2c_writes.py` for per-function I2C writes and `ks_property_sets.py` for the Windows KS
property tables.
