//! Capture by explicit framestore slot index (doc 11 §5): with an index >= 0 the driver never
//! substitutes its NoSignal/Locking placeholder images, so whatever the FPGA wrote is returned.
//!
//! Every slot is read in order (unless `newest_only`), and each frame is checked against the
//! device timestamps for skipped frames (gaps) and for being overwritten while it was read (torn).

use std::fs::File;
use std::io::{BufWriter, Write};
use std::ptr::null;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};

use super::ks::Event;
use super::sdk::{self, api, check, Channel};
use crate::analyze::CaptureMeta;
use crate::fourcc::Format;
use crate::session::Session;
use crate::say;

pub struct Spec {
    pub fmt: Format,
    pub cx: usize,
    pub cy: usize,
    pub frames: u32,
    pub color: i32,
    pub quant: i32,
    pub sequential: bool,
    pub stall: Duration,
    pub sample_rate_hz: Option<f64>,
    pub mode: String,
    pub notes: Vec<String>,
}

#[allow(dead_code)]
pub struct Summary {
    pub captured: u32,
    pub gaps: i64,
    pub torn: u32,
    pub stalled: bool,
}

const POOL: usize = 6;

/// `tick` runs about every 100 ms during capture (register watchdogs, state logging).
pub fn run(ch: &Channel, spec: &Spec, session: &Session, tick: &mut dyn FnMut(&Channel) -> Result<()>) -> Result<Summary> {
    let stride = spec.fmt.min_stride(spec.cx);
    let frame_bytes = stride * spec.cy;
    let a = api();
    say!(
        "capture: {} {}x{} stride {} ({} KiB/frame), {} frames, {} slots",
        spec.fmt.name(),
        spec.cx,
        spec.cy,
        stride,
        frame_bytes / 1024,
        spec.frames,
        if spec.sequential { "every" } else { "newest" }
    );

    let cap_ev = Event::new(false)?;
    check(unsafe { (a.MWStartVideoCapture)(ch.h, cap_ev.0) }, "MWStartVideoCapture")?;
    let _stop = Guard(|| unsafe {
        (api().MWStopVideoCapture)(ch.h);
    });

    let notify_ev = Event::new(false)?;
    let mask = sdk::NOTIFY_VIDEO_FRAME_BUFFERED
        | sdk::NOTIFY_VIDEO_SIGNAL_CHANGE
        | sdk::NOTIFY_INPUT_SPECIFIC_CHANGE
        | sdk::NOTIFY_VIDEO_INPUT_SOURCE_CHANGE;
    let notify = unsafe { (a.MWRegisterNotify)(ch.h, notify_ev.0, mask) };
    if notify == 0 {
        say!("  MWRegisterNotify failed: polling the buffer info only");
    }
    let _unreg = Guard(|| unsafe {
        if notify != 0 {
            (api().MWUnregisterNotify)(ch.h, notify);
        }
    });

    // Buffer pool: pinned once, cycled between this thread and the file writer.
    let (free_tx, free_rx) = mpsc::channel::<Vec<u8>>();
    let mut pinned = Vec::new();
    for _ in 0..POOL {
        let mut b = vec![0u8; frame_bytes];
        if unsafe { (a.MWPinVideoBuffer)(ch.h, b.as_mut_ptr(), frame_bytes as u32) } == sdk::MW_SUCCEEDED {
            pinned.push(b.as_mut_ptr() as usize);
        }
        free_tx.send(b)?;
    }
    let (work_tx, work_rx) = mpsc::sync_channel::<(Vec<u8>, String)>(POOL);
    let raw_path = session.path("frames.raw");
    let csv_path = session.path("frames.csv");
    let writer = thread::spawn(move || -> Result<()> {
        let mut raw = BufWriter::with_capacity(8 << 20, File::create(raw_path)?);
        let mut csv = BufWriter::new(File::create(csv_path)?);
        writeln!(csv, "index,slot,start_100ns,buffered_100ns,dt_100ns,gap_frames,torn,read_us")?;
        for (buf, row) in work_rx {
            raw.write_all(&buf)?;
            csv.write_all(row.as_bytes())?;
            let _ = free_tx.send(buf);
        }
        raw.flush()?;
        csv.flush()?;
        Ok(())
    });

    let bi0 = ch.buffer_info()?;
    let cmax = bi0.max_frames.max(1);
    say!("  framestore: {} slots, newest buffered {}, buffering {}", { bi0.max_frames }, bi0.newest_buffered, bi0.newest_buffering);

    let t_start = Instant::now();
    let mut last_slot = bi0.newest_buffered;
    let mut last_new = Instant::now();
    let mut last_tick = Instant::now() - Duration::from_secs(1);
    let mut prev_start: Option<i64> = None;
    let mut dts: Vec<i64> = Vec::new();
    let (mut captured, mut gaps, mut torn, mut behind_max, mut stalled) = (0u32, 0i64, 0u32, 0u32, false);
    let mut last_state = ch.signal().map(|s| s.state).unwrap_or(-1);

    'outer: while captured < spec.frames && !crate::stopped() {
        if notify_ev.wait(5) && notify != 0 {
            let mut st = 0u64;
            unsafe { (a.MWGetNotifyStatus)(ch.h, notify, &mut st) };
            if st & !sdk::NOTIFY_VIDEO_FRAME_BUFFERED != 0 {
                let s = ch.signal()?;
                say!(
                    "  [{:7.3}s] notify {st:#x}: signal {} {}x{} total {}x{}",
                    t_start.elapsed().as_secs_f64(),
                    sdk::state_name(s.state),
                    { s.cx },
                    { s.cy },
                    { s.cx_total },
                    { s.cy_total }
                );
            }
        }
        if last_tick.elapsed() >= Duration::from_millis(100) {
            last_tick = Instant::now();
            tick(ch)?;
            let st = ch.signal().map(|s| s.state).unwrap_or(-1);
            if st != last_state {
                say!("  [{:7.3}s] signal state {} -> {}", t_start.elapsed().as_secs_f64(), sdk::state_name(last_state), sdk::state_name(st));
                last_state = st;
            }
        }

        let bi = ch.buffer_info()?;
        let newest = bi.newest_buffered;
        if newest == last_slot {
            if last_new.elapsed() > spec.stall {
                say!("  no new frame for {:.1}s: stopping (FPGA input writer not running?)", spec.stall.as_secs_f64());
                stalled = true;
                break;
            }
            continue;
        }
        let n_new = (newest as u32 + cmax - last_slot as u32) % cmax;
        behind_max = behind_max.max(n_new);
        let slots: Vec<u8> = if spec.sequential {
            (1..=n_new).map(|k| ((last_slot as u32 + k) % cmax) as u8).collect()
        } else {
            vec![newest]
        };
        for slot in slots {
            if captured >= spec.frames {
                break 'outer;
            }
            let fi0 = ch.frame_info(slot)?;
            let mut buf = free_rx.recv().map_err(|_| anyhow!("writer thread ended"))?;
            let t0 = Instant::now();
            let r = unsafe {
                (a.MWCaptureVideoFrameToVirtualAddressEx)(
                    ch.h,
                    slot as i32,
                    buf.as_mut_ptr(),
                    frame_bytes as u32,
                    stride as u32,
                    0,
                    0,
                    spec.fmt.fourcc(),
                    spec.cx as i32,
                    spec.cy as i32,
                    0,
                    0,
                    0,
                    null(),
                    0,
                    100,
                    0,
                    100,
                    0,
                    0, // MWCAP_VIDEO_DEINTERLACE_WEAVE
                    0, // MWCAP_VIDEO_ASPECT_RATIO_IGNORE
                    null(),
                    null(),
                    0,
                    0,
                    spec.color,
                    spec.quant,
                    sdk::SAT_UNKNOWN,
                )
            };
            check(r, "MWCaptureVideoFrameToVirtualAddressEx")?;
            loop {
                if !cap_ev.wait(2000) {
                    bail!("capture of slot {slot} did not complete within 2 s");
                }
                if ch.capture_status()?.frame_completed != 0 {
                    break;
                }
            }
            let read_us = t0.elapsed().as_micros();
            let fi1 = ch.frame_info(slot)?;
            let start = fi1.field_start_times[0];
            let is_torn = fi0.field_start_times[0] != start;
            let dt = prev_start.map(|p| start - p).unwrap_or(0);
            if dt > 0 && dts.len() < 32 {
                dts.push(dt);
            }
            let period = median(&dts);
            let gap = if period > 0 && dt > 0 { ((dt as f64 / period as f64).round() as i64 - 1).max(0) } else { 0 };
            gaps += gap;
            torn += is_torn as u32;
            let row = format!(
                "{captured},{slot},{start},{},{dt},{gap},{},{read_us}\n",
                { fi1.field_buffered_times }[0],
                is_torn as u8
            );
            work_tx.send((buf, row)).map_err(|_| anyhow!("writer thread ended"))?;
            prev_start = Some(start);
            captured += 1;
        }
        last_slot = newest;
        last_new = Instant::now();
    }

    drop(work_tx);
    writer.join().map_err(|_| anyhow!("writer thread panicked"))??;
    for p in pinned {
        unsafe { (a.MWUnpinVideoBuffer)(ch.h, p as *mut u8) };
    }

    let secs = t_start.elapsed().as_secs_f64();
    let period = median(&dts);
    say!(
        "  captured {captured} frames in {secs:.2}s ({:.1} fps, {:.1} MB/s); skipped frames {gaps}, torn {torn}, max slots behind {behind_max}; device frame period {}",
        captured as f64 / secs,
        captured as f64 * frame_bytes as f64 / secs / 1e6,
        if period > 0 { format!("{:.3} ms", period as f64 / 1e4) } else { "unknown (timestamps static)".into() }
    );
    let mut notes = spec.notes.clone();
    if period > 0 {
        let implied = (spec.cx * spec.cy) as f64 / (period as f64 * 1e-7);
        notes.push(format!(
            "device frame period {:.4} ms; cx*cy/period = {:.4} MSPS (equals the sample rate only if the window covers the whole CP frame)",
            period as f64 / 1e4,
            implied / 1e6
        ));
    }
    session.write_json(
        "capture.json",
        &CaptureMeta {
            format: spec.fmt,
            cx: spec.cx,
            cy: spec.cy,
            stride,
            frame_bytes,
            frames: captured as usize,
            sample_rate_hz: spec.sample_rate_hz,
            mode: spec.mode.clone(),
            notes,
        },
    )?;
    Ok(Summary { captured, gaps, torn, stalled })
}

fn median(v: &[i64]) -> i64 {
    if v.is_empty() {
        return 0;
    }
    let mut s = v.to_vec();
    s.sort_unstable();
    s[s.len() / 2]
}

struct Guard<F: FnMut()>(F);

impl<F: FnMut()> Drop for Guard<F> {
    fn drop(&mut self) {
        (self.0)()
    }
}
