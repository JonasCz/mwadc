//! Experimental: probe the card's other DMA formats and the reader's stall tolerance.
//!
//!   fmtprobe <device> <rate MSPS> <arm: rgb10|y16> compare <FOURCC>...
//!       reads one framestore slot in the arm format, then the same slot in each FOURCC, and compares
//!   fmtprobe <device> <rate MSPS> <arm> stream <FOURCC> <bytes/px> <seconds> [stall_ms every_frames]
//!       reads every slot like core's Stream (no sink), optionally sleeping stall_ms every N frames
#![cfg(windows)]

use std::ptr::null;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use mwadc_core::config::CaptureConfig;
use mwadc_core::fourcc::{fourcc, Format};
use mwadc_core::win::ks::Event;
use mwadc_core::win::sdk::{self, api, check, Channel};
use mwadc_core::win::{Device, Selector};

fn cc(s: &str) -> u32 {
    let b = s.as_bytes();
    let mut a = [b' '; 4];
    a[..b.len().min(4)].copy_from_slice(&b[..b.len().min(4)]);
    fourcc(&a)
}

struct Buf(Vec<u8>, usize);
impl Buf {
    fn new(len: usize) -> Buf {
        let v = vec![0u8; len + 4096];
        let off = (4096 - (v.as_ptr() as usize % 4096)) % 4096;
        Buf(v, off)
    }
    fn ptr(&mut self) -> *mut u8 {
        unsafe { self.0.as_mut_ptr().add(self.1) }
    }
    fn slice(&self, n: usize) -> &[u8] {
        &self.0[self.1..self.1 + n]
    }
}

/// Read `slot` in `fcc`; returns (result, read µs, frame start before, after).
fn read(ch: &Channel, ev: &Event, slot: u8, buf: &mut Buf, size: usize, stride: usize, fcc: u32, cx: usize, cy: usize, color: i32) -> Result<(i32, u32, i64, i64)> {
    let a = api();
    let f0 = { ch.frame_info(slot)?.field_start_times }[0];
    let t0 = Instant::now();
    let r = unsafe {
        (a.MWCaptureVideoFrameToVirtualAddressEx)(
            ch.h, slot as i32, buf.ptr(), size as u32, stride as u32, 0, 0, fcc, cx as i32, cy as i32, 0, 0, 0, null(), 0, 100, 0, 100, 0, 0, 0,
            null(), null(), 0, 0, color, sdk::QUANT_FULL, sdk::SAT_UNKNOWN,
        )
    };
    if r != sdk::MW_SUCCEEDED {
        return Ok((r, 0, f0, f0));
    }
    loop {
        if !ev.wait(2000) {
            bail!("capture of slot {slot} did not complete");
        }
        if ch.capture_status()?.frame_completed != 0 {
            break;
        }
    }
    let us = t0.elapsed().as_micros() as u32;
    let f1 = { ch.frame_info(slot)?.field_start_times }[0];
    Ok((r, us, f0, f1))
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let dev_n: i32 = args[1].parse()?;
    let rate: f64 = args[2].parse::<f64>()? * 1e6;
    let arm_fmt = if args[3] == "y16" { Format::Y16 } else { Format::Rgb10 };
    let mode = args[4].as_str();

    let devs = mwadc_core::win::list(None)?;
    let idx = devs.iter().find(|d| d.board as i32 == dev_n && d.channel == 0).map(|d| d.index).unwrap_or(dev_n);
    let mut dev = Device::open(&Selector { board: None, channel: 0, device: Some(idx) }, None)?;
    let mut cfg = CaptureConfig::for_board(mwadc_core::board::require(dev.info().product_id, &dev.info().product)?);
    cfg.rate_hz = rate;
    cfg.format = arm_fmt;
    if let Ok(s) = std::env::var("MWADC_PROBE_SET") {
        for kv in s.split(';').filter(|k| !k.is_empty()) {
            let (k, v) = kv.split_once('=').unwrap();
            cfg.set(k, v)?;
        }
    }
    let armed = dev.arm(&cfg)?.clone();
    let (cx, cy) = (armed.geometry.cx, armed.geometry.cy);
    let period = (cx * cy) as f64 / armed.geometry.sample_rate_hz * 1e7;
    println!("armed {} {:.3} MSPS, {cx}x{cy}, frame {:.2} ms", arm_fmt.name(), armed.geometry.sample_rate_hz / 1e6, period / 1e4);
    let ch = dev.channel();
    let a = api();
    let ev = Event::new(false)?;
    check(unsafe { (a.MWStartVideoCapture)(ch.h, ev.0) }, "MWStartVideoCapture")?;
    std::thread::sleep(Duration::from_millis(1000));
    let color = if arm_fmt == Format::Rgb10 { sdk::COLOR_RGB } else { sdk::COLOR_YUV601 };
    let res = (|| -> Result<()> {
        match mode {
            "compare" => {
                let refsize = armed.geometry.frame_bytes;
                let mut rbuf = Buf::new(refsize);
                for name in &args[5..] {
                    // bytes per pixel guess for size; planar 4:2:0 gets 1.5 lines per line
                    let (bpp, planar) = match name.as_str() {
                        "RGB" | "BGR" => (3.0, false),
                        "RGBA" | "BGRA" | "ARGB" | "ABGR" => (4.0, false),
                        "NV12" | "NV21" | "I420" | "YV12" => (1.0, true),
                        "YUY2" | "YUYV" | "UYVY" => (2.0, false),
                        _ => (1.0, false),
                    };
                    let stride = ((cx as f64 * bpp) as usize + 3) & !3;
                    let size = stride * cy + if planar { stride * cy / 2 } else { 0 };
                    let mut buf = Buf::new(size);
                    let slot = ch.buffer_info()?.newest_buffered;
                    let (r0, us0, a0, b0) = read(ch, &ev, slot, &mut rbuf, refsize, armed.geometry.stride, arm_fmt.fourcc(), cx, cy, color)?;
                    let (r1, us1, a1, b1) = read(ch, &ev, slot, &mut buf, size, stride, cc(name), cx, cy, color)?;
                    let same = r0 == 0 && r1 == 0 && a0 == b0 && a1 == b1 && b0 == b1;
                    println!("{name:5}: result {r1}, read {us1} us ({:.0} MB/s); ref read {us0} us; same frame {same}", size as f64 / us1.max(1) as f64);
                    if r1 != 0 || !same {
                        continue;
                    }
                    // Per channel: histogram of (8-bit value, 10-bit ref) pairs → mapping.
                    let refb = rbuf.slice(refsize);
                    let out = buf.slice(size);
                    let n = cx * cy;
                    let ref_at = |i: usize, c: usize| -> u32 {
                        let (y, x) = (i / cx, i % cx);
                        if arm_fmt == Format::Rgb10 {
                            let o = y * armed.geometry.stride + x * 4;
                            let w = u32::from_le_bytes([refb[o], refb[o + 1], refb[o + 2], refb[o + 3]]);
                            // c: 0=R(adc2) 1=G(adc0) 2=B(adc1)
                            (w >> [20, 10, 0][c]) & 0x3FF
                        } else {
                            let o = y * armed.geometry.stride + x * 2;
                            (u16::from_le_bytes([refb[o], refb[o + 1]]) >> 6) as u32
                        }
                    };
                    let chans: Vec<(&str, usize, usize)> = match name.as_str() {
                        // (label, ref channel, byte offset within pixel)
                        "RGB" => vec![("b0/adc1", 2, 0), ("b1/adc0", 1, 1), ("b2/adc2", 0, 2)],
                        "BGR" => vec![("b0/adc2", 0, 0), ("b1/adc0", 1, 1), ("b2/adc1", 2, 2)],
                        "BGRA" => vec![("B/adc1", 2, 0), ("G/adc0", 1, 1), ("R/adc2", 0, 2)],
                        "RGBA" => vec![("R/adc2", 0, 0), ("G/adc0", 1, 1), ("B/adc1", 2, 2)],
                        _ => vec![("Y/adc0", if arm_fmt == Format::Rgb10 { 1 } else { 0 }, 0)],
                    };
                    let step = if name.len() == 3 { 3 } else if bpp == 4.0 { 4 } else if bpp == 2.0 { 2 } else { 1 };
                    for (label, rc, off) in chans {
                        let mut map = vec![[0u64; 256]; 1024];
                        for i in 0..n {
                            let (y, x) = (i / cx, i % cx);
                            let v = out[y * stride + x * step + off];
                            map[ref_at(i, rc) as usize][v as usize] += 1;
                        }
                        // For each 10-bit code: the most common 8-bit value; then test hypotheses.
                        let (mut tr, mut rd, mut tot, mut other) = (0u64, 0u64, 0u64, 0u64);
                        let mut examples = Vec::new();
                        let mut seen8 = [false; 256];
                        for (c10, row) in map.iter().enumerate() {
                            for (v8, &k) in row.iter().enumerate() {
                                if k == 0 {
                                    continue;
                                }
                                seen8[v8] = true;
                                tot += k;
                                let t = c10 as u32 >> 2;
                                let r = ((c10 as u32 + 2) >> 2).min(255);
                                if v8 as u32 == t {
                                    tr += k;
                                }
                                if v8 as u32 == r {
                                    rd += k;
                                }
                                if v8 as u32 != t && v8 as u32 != r {
                                    other += k;
                                }
                                if examples.len() < 12 && c10 % 1 == 0 && row.iter().filter(|&&q| q > 0).count() >= 1 && k > 0 && (c10 % 37 == 0) {
                                    examples.push(format!("{c10}->{v8}x{k}"));
                                }
                            }
                        }
                        let codes10 = map.iter().filter(|r| r.iter().any(|&k| k > 0)).count();
                        let codes8 = seen8.iter().filter(|&&s| s).count();
                        println!(
                            "   {label}: {codes10} distinct 10-bit codes, {codes8} 8-bit; matches truncation {:.3}%, rounding {:.3}%, neither {:.3}%  e.g. {}",
                            tr as f64 * 100.0 / tot as f64,
                            rd as f64 * 100.0 / tot as f64,
                            other as f64 * 100.0 / tot as f64,
                            examples.join(" ")
                        );
                        // Least squares: v8 ~ R10 + G10 + B10 + own(x-1) + own(x+1) + 1, per pixel
                        // (noise is independent per channel and sample, so mixing/filtering shows up).
                        if arm_fmt == Format::Rgb10 {
                            let mut ata = [[0f64; 6]; 6];
                            let mut atb = [0f64; 6];
                            for i in (0..n).step_by(7) {
                                let x = i % cx;
                                if x == 0 || x + 1 >= cx {
                                    continue;
                                }
                                let r = [ref_at(i, 0) as f64, ref_at(i, 1) as f64, ref_at(i, 2) as f64, ref_at(i - 1, rc) as f64, ref_at(i + 1, rc) as f64, 1.0];
                                let y = out[(i / cx) * stride + x * step + off] as f64;
                                for p in 0..6 {
                                    atb[p] += r[p] * y;
                                    for q in 0..6 {
                                        ata[p][q] += r[p] * r[q];
                                    }
                                }
                            }
                            // Gaussian elimination
                            let mut m = ata;
                            let mut b = atb;
                            for c in 0..6 {
                                let piv = (c..6).max_by(|&a, &bb| m[a][c].abs().partial_cmp(&m[bb][c].abs()).unwrap()).unwrap();
                                m.swap(c, piv);
                                b.swap(c, piv);
                                for r2 in 0..6 {
                                    if r2 != c && m[c][c] != 0.0 {
                                        let f = m[r2][c] / m[c][c];
                                        for q in 0..6 {
                                            m[r2][q] -= f * m[c][q];
                                        }
                                        b[r2] -= f * b[c];
                                    }
                                }
                            }
                            let co: Vec<String> = (0..6).map(|c| format!("{:.4}", b[c] / m[c][c])).collect();
                            println!("   {label}: fit v8 = R10*{} + G10*{} + B10*{} + own[x-1]*{} + own[x+1]*{} + {}", co[0], co[1], co[2], co[3], co[4], co[5]);
                        }
                        // Codes where the mapping is ambiguous (several 8-bit values): dithering?
                        let multi = map.iter().filter(|r| r.iter().filter(|&&k| k > 0).count() > 1).count();
                        println!("   {label}: 10-bit codes mapping to more than one 8-bit value: {multi}");
                        let mut rows = Vec::new();
                        for (c10, row) in map.iter().enumerate() {
                            let vs: Vec<String> = row.iter().enumerate().filter(|(_, &k)| k > 0).map(|(v, k)| format!("{v}:{k}")).collect();
                            if !vs.is_empty() && rows.len() < 14 {
                                rows.push(format!("{c10}=>[{}]", vs.join(",")));
                            }
                        }
                        println!("   {label}: {}", rows.join(" "));
                    }
                }
            }
            "stream" => {
                let name = &args[5];
                let bpp: usize = args[6].parse()?;
                let secs: f64 = args[7].parse()?;
                let stall_ms: u64 = args.get(8).map(|s| s.parse()).transpose()?.unwrap_or(0);
                let every: u64 = args.get(9).map(|s| s.parse()).transpose()?.unwrap_or(0);
                let stride = (cx * bpp + 3) & !3;
                let size = stride * cy;
                let mut bufs = [Buf::new(size), Buf::new(size)];
                for b in bufs.iter_mut() {
                    if unsafe { (a.MWPinVideoBuffer)(ch.h, b.ptr(), size as u32) } != 0 {
                        println!("pin failed");
                    }
                }
                let fcc = cc(name);
                let cmax = ch.buffer_info()?.max_frames.max(1);
                let mut last = ch.buffer_info()?.newest_buffered;
                let t = Instant::now();
                let (mut n, mut gaps, mut torn, mut prev) = (0u64, 0u64, 0u64, None::<i64>);
                let mut reads: Vec<u32> = Vec::new();
                let mut behind_max = 0;
                let mut events = Vec::new();
                while t.elapsed().as_secs_f64() < secs {
                    let newest = ch.buffer_info()?.newest_buffered;
                    if newest == last {
                        std::thread::sleep(Duration::from_millis(1));
                        continue;
                    }
                    let k_new = (newest as u32 + cmax - last as u32) % cmax;
                    behind_max = behind_max.max(k_new);
                    for k in 1..=k_new {
                        let slot = ((last as u32 + k) % cmax) as u8;
                        if every > 0 && stall_ms > 0 && n > 0 && n % every == 0 {
                            std::thread::sleep(Duration::from_millis(stall_ms));
                        }
                        let (r, us, f0, f1) = read(ch, &ev, slot, &mut bufs[(n % 2) as usize], size, stride, fcc, cx, cy, color)?;
                        if r != 0 {
                            bail!("{name}: capture call failed: {r}");
                        }
                        reads.push(us);
                        let is_torn = f0 != f1;
                        let gap = prev.map(|p| ((((f1 - p) as f64) / period).round() as i64 - 1).max(0) as u64).unwrap_or(0);
                        if gap > 0 || is_torn {
                            events.push(format!("[{:.2}s f{n}: {gap} lost{}]", t.elapsed().as_secs_f64(), if is_torn { " torn" } else { "" }));
                        }
                        gaps += gap;
                        torn += is_torn as u64;
                        prev = Some(f1);
                        n += 1;
                    }
                    last = newest;
                }
                reads.sort_unstable();
                let pct = |p: f64| reads[((reads.len() - 1) as f64 * p) as usize] as f64 / 1e3;
                println!(
                    "{name} x{bpp}: {n} frames in {:.1} s, lost {gaps}, torn {torn}, max behind {behind_max}; read ms p50 {:.2} p99 {:.2} max {:.2} = {:.0}% of the {:.2} ms period, {:.0} MB/s",
                    t.elapsed().as_secs_f64(),
                    pct(0.5),
                    pct(0.99),
                    pct(1.0),
                    pct(0.5) * 1e4 / period * 100.0,
                    period / 1e4,
                    size as f64 / (pct(0.5) * 1e3)
                );
                if !events.is_empty() {
                    println!("  {}", events.iter().take(20).cloned().collect::<Vec<_>>().join(" "));
                }
                for b in bufs.iter_mut() {
                    unsafe { (a.MWUnpinVideoBuffer)(ch.h, b.ptr()) };
                }
            }
            "queue" => {
                // Two capture requests in flight: does the driver accept and complete both?
                let size = armed.geometry.frame_bytes;
                let stride = armed.geometry.stride;
                let mut b1 = Buf::new(size);
                let mut b2 = Buf::new(size);
                for _ in 0..4 {
                    std::thread::sleep(Duration::from_millis(150));
                    let cmax = ch.buffer_info()?.max_frames;
                    let newest = ch.buffer_info()?.newest_buffered;
                    let s1 = ((newest as u32 + cmax - 1) % cmax) as u8;
                    let s2 = newest;
                    let call = |slot: u8, b: &mut Buf| unsafe {
                        (a.MWCaptureVideoFrameToVirtualAddressEx)(
                            ch.h, slot as i32, b.ptr(), size as u32, stride as u32, 0, 100 + slot as u64, arm_fmt.fourcc(), cx as i32, cy as i32, 0, 0, 0, null(), 0, 100, 0, 100, 0, 0, 0,
                            null(), null(), 0, 0, color, sdk::QUANT_FULL, sdk::SAT_UNKNOWN,
                        )
                    };
                    b1.0.iter_mut().for_each(|x| *x = 0);
                    b2.0.iter_mut().for_each(|x| *x = 0);
                    let t = Instant::now();
                    let r1 = call(s1, &mut b1);
                    let t1 = t.elapsed().as_micros();
                    let r2 = call(s2, &mut b2);
                    let t2 = t.elapsed().as_micros();
                    let mut events = Vec::new();
                    if std::env::var_os("PROBE_LATE").is_some() {
                        std::thread::sleep(Duration::from_millis(120));
                        let sig = ev.wait(0);
                        let mut v = Vec::new();
                        for _ in 0..4 { let st = ch.capture_status()?; v.push(format!("c={} ctx={}", st.frame_completed, { st.context })); }
                        println!("late: event {sig}, status x4: {v:?}, event after {}", ev.wait(0));
                        continue;
                    }
                    for _ in 0..4 {
                        if !ev.wait(500) {
                            break;
                        }
                        let st = ch.capture_status()?;
                        events.push(format!("{}us completed={} cy={} ctx={} frame={}", t.elapsed().as_micros(), st.frame_completed, { st.cy_completed }, { st.context }, { st.frame }));
                        if st.frame_completed != 0 && events.len() >= 2 {
                            break;
                        }
                    }
                    let nz = |b: &Buf| b.slice(size).iter().rposition(|&x| x != 0).map(|p| p * 100 / size).unwrap_or(0);
                    println!("slots {s1},{s2}: r1 {r1} (call {t1} us) r2 {r2} (call {t2} us); events {:?}; buf1 filled to {}%, buf2 {}%", events, nz(&b1), nz(&b2));
                }
            }
            "records" => {
                // How many status records does one capture produce?
                let size = armed.geometry.frame_bytes;
                let mut b = Buf::new(size);
                for _ in 0..3 {
                    std::thread::sleep(Duration::from_millis(100));
                    let slot = ch.buffer_info()?.newest_buffered;
                    let t = Instant::now();
                    let r = unsafe {
                        (a.MWCaptureVideoFrameToVirtualAddressEx)(
                            ch.h, slot as i32, b.ptr(), size as u32, armed.geometry.stride as u32, 0, 7, arm_fmt.fourcc(), cx as i32, cy as i32, 0, 0, 0, null(), 0, 100, 0, 100, 0, 0, 0,
                            null(), null(), 0, 0, color, sdk::QUANT_FULL, sdk::SAT_UNKNOWN,
                        )
                    };
                    let mut recs = Vec::new();
                    let mut evs = 0;
                    while t.elapsed() < Duration::from_millis(120) {
                        if ev.wait(1) { evs += 1; }
                        loop {
                            let st = ch.capture_status()?;
                            if { st.context } == 0 { break; }
                            recs.push(format!("{:.1}ms c={} cy={}", t.elapsed().as_secs_f64() * 1e3, st.frame_completed, { st.cy_completed }));
                        }
                    }
                    println!("r={r} events {evs}, {} records: {}", recs.len(), recs.join(" | "));
                }
            }
            _ => bail!("mode?"),
        }
        Ok(())
    })();
    unsafe { (a.MWStopVideoCapture)(ch.h) };
    let r2 = dev.restore();
    res?;
    r2
}

