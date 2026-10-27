//! Offline analysis of a capture session (runs on any OS).
//!
//! Answers, from the data alone:
//! - is the data live ADC samples or a frozen/placeholder image (frame uniqueness)?
//! - which bits of the pixel word carry data and how many are significant (Q15/Q16)?
//! - is there a per-line DC step (clamp behaviour, Q2)?
//! - with a sine on the input: its frequency, and whether line and frame boundaries are
//!   contiguous or lose samples (Q14), measured from the tone's phase.

use std::collections::HashSet;
use std::f64::consts::PI;
use std::fs;
use std::path::Path;

use anyhow::{bail, Context, Result};
use rustfft::{num_complex::Complex, FftPlanner};
use serde::{Deserialize, Serialize};

use crate::fourcc::{extract, pixel_word, Format};
use crate::say;

/// `capture.json` next to `frames.raw` (frames back to back, `frame_bytes` each).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaptureMeta {
    pub format: Format,
    pub cx: usize,
    pub cy: usize,
    pub stride: usize,
    pub frame_bytes: usize,
    pub frames: usize,
    /// Nominal ADC sample rate if known (free-run plan or donor pixel clock).
    pub sample_rate_hz: Option<f64>,
    pub mode: String,
    pub notes: Vec<String>,
}

pub struct Opts {
    /// Field for the in-depth analysis; None = the one with the largest spread.
    pub field: Option<usize>,
    pub tone_hz: Option<f64>,
    pub rate_hz: Option<f64>,
    pub export: Option<String>,
    /// Subtract each line's mean before exporting.
    pub line_dc: bool,
    pub max_frames: usize,
}

pub fn run(dir: &Path, o: &Opts) -> Result<()> {
    let meta: CaptureMeta = serde_json::from_slice(
        &fs::read(dir.join("capture.json")).with_context(|| format!("no capture.json in {}", dir.display()))?,
    )?;
    let raw = fs::read(dir.join("frames.raw")).context("reading frames.raw")?;
    let nframes = (raw.len() / meta.frame_bytes).min(o.max_frames);
    if nframes == 0 {
        bail!("frames.raw holds no complete frame");
    }
    let rate = o.rate_hz.or(meta.sample_rate_hz);
    let fmt = meta.format;
    let bpp = fmt.bytes_per_pixel();
    let fields = fmt.fields();
    let gaps = read_gaps(dir);

    say!("== analysis of {} ==", dir.display());
    say!(
        "format {} {}x{} stride {} | {} of {} frames | mode {} | rate {}",
        fmt.name(),
        meta.cx,
        meta.cy,
        meta.stride,
        nframes,
        raw.len() / meta.frame_bytes,
        meta.mode,
        rate.map(|r| format!("{:.6} MSPS", r / 1e6)).unwrap_or_else(|| "unknown".into())
    );

    // Frame uniqueness: a static picture means a placeholder image or a writer that isn't running.
    let hashes: Vec<u64> = (0..nframes).map(|i| fnv(&raw[i * meta.frame_bytes..(i + 1) * meta.frame_bytes])).collect();
    let distinct: HashSet<u64> = hashes.iter().copied().collect();
    let repeats = hashes.windows(2).filter(|w| w[0] == w[1]).count();
    say!("frames: {} distinct of {}, {} consecutive repeats", distinct.len(), nframes, repeats);
    if distinct.len() == 1 && nframes > 1 {
        say!("  !! every frame is identical: not live ADC data (status image, frozen slot, or writer stopped)");
    }

    // Unpack the active area of each frame into per-field sample streams.
    let mut chans: Vec<Vec<u16>> = vec![Vec::with_capacity(nframes * meta.cx * meta.cy); fields.len()];
    let pix_bits = bpp * 8;
    let mut ones = vec![0u64; pix_bits];
    let mut toggles = vec![0u64; pix_bits];
    let mut npix = 0u64;
    for fi in 0..nframes {
        let frame = &raw[fi * meta.frame_bytes..(fi + 1) * meta.frame_bytes];
        for y in 0..meta.cy {
            let line = &frame[y * meta.stride..y * meta.stride + meta.cx * bpp];
            let mut prev = None;
            for px in line.chunks_exact(bpp) {
                let w = pixel_word(px);
                for (ch, fl) in chans.iter_mut().zip(fields) {
                    ch.push(extract(w, fl) as u16);
                }
                for b in 0..pix_bits {
                    ones[b] += ((w >> b) & 1) as u64;
                }
                if let Some(p) = prev {
                    let t = w ^ p;
                    for b in 0..pix_bits {
                        toggles[b] += ((t >> b) & 1) as u64;
                    }
                }
                prev = Some(w);
                npix += 1;
            }
        }
    }

    say!("bit activity of the {pix_bits}-bit pixel word (ones% / toggle%, MSB first):");
    for hi in (0..pix_bits).step_by(8).rev() {
        let mut s = String::new();
        for b in (hi..hi + 8).rev() {
            s.push_str(&format!(
                " b{b:02}:{:>3.0}/{:<3.0}",
                ones[b] as f64 * 100.0 / npix as f64,
                toggles[b] as f64 * 100.0 / npix as f64
            ));
        }
        say!(" {s}");
    }
    say!("  (bits stuck at 0% or 100% carry no data; a live ADC LSB toggles ~50%)");

    for (fl, ch) in fields.iter().zip(&chans) {
        let st = Stats::of(ch);
        say!(
            "field {:<6} bits {:>2}..{:<2}: min {:>5} max {:>5} mean {:>9.2} std {:>8.2} | {} distinct codes, low {} bits always 0, used bit mask {:#x}",
            fl.name,
            fl.lsb,
            fl.lsb + fl.bits - 1,
            st.min,
            st.max,
            st.mean,
            st.std,
            st.distinct,
            st.zero_lsbs,
            st.or_mask
        );
    }

    let field = match o.field {
        Some(f) => f.min(fields.len() - 1),
        None => (0..fields.len()).max_by(|&a, &b| Stats::of(&chans[a]).std.total_cmp(&Stats::of(&chans[b]).std)).unwrap_or(0),
    };
    let ch = &chans[field];
    let fname = fields[field].name;
    line_dc(ch, meta.cx, meta.cy, nframes, fname);

    let nu0 = spectrum(ch, meta.cx, meta.cx * meta.cy, rate, fname)?;
    let nu = match (o.tone_hz, rate) {
        (Some(t), Some(r)) => Some(t / r),
        (Some(_), None) => {
            say!("--tone needs a sample rate (pass --rate); using the strongest spectral peak instead");
            nu0
        }
        (None, _) => nu0,
    };
    if let Some(nu) = nu {
        continuity(ch, meta.cx, meta.cy, nframes, nu, rate, &gaps);
    }

    if let Some(kind) = &o.export {
        for (fl, ch) in fields.iter().zip(&chans) {
            if o.line_dc {
                export(dir, &remove_line_dc(ch, meta.cx, fl.bits), fl.bits, fl.name, kind, rate)?;
            } else {
                export(dir, ch, fl.bits, fl.name, kind, rate)?;
            }
        }
    }
    Ok(())
}

struct Stats {
    min: u16,
    max: u16,
    mean: f64,
    std: f64,
    distinct: usize,
    zero_lsbs: u32,
    or_mask: u32,
}

impl Stats {
    fn of(v: &[u16]) -> Stats {
        let mut hist = vec![0u32; 65_536];
        let (mut s, mut s2, mut or) = (0f64, 0f64, 0u32);
        for &x in v {
            hist[x as usize] += 1;
            s += x as f64;
            s2 += (x as f64) * (x as f64);
            or |= x as u32;
        }
        let n = v.len().max(1) as f64;
        let mean = s / n;
        Stats {
            min: v.iter().copied().min().unwrap_or(0),
            max: v.iter().copied().max().unwrap_or(0),
            mean,
            std: (s2 / n - mean * mean).max(0.0).sqrt(),
            distinct: hist.iter().filter(|&&c| c > 0).count(),
            zero_lsbs: if or == 0 { 16 } else { or.trailing_zeros() },
            or_mask: or,
        }
    }
}

fn line_dc(ch: &[u16], cx: usize, cy: usize, nframes: usize, name: &str) {
    let means: Vec<f64> = ch.chunks_exact(cx).map(|l| l.iter().map(|&x| x as f64).sum::<f64>() / cx as f64).collect();
    let n = means.len() as f64;
    let m = means.iter().sum::<f64>() / n;
    let sd = (means.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / n).sqrt();
    let jump = means.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
    let all = Stats::of(ch);
    say!(
        "line DC ({name}): line-mean std {sd:.2} (sample std {:.2}), max line-to-line jump {jump:.2} over {} lines in {nframes} frame(s) of {cy}",
        all.std,
        means.len()
    );
    let per_frame = cx * cy;
    if nframes > 1 && ch.len() >= 2 * per_frame {
        let fm: Vec<f64> =
            ch.chunks_exact(per_frame).map(|f| f.iter().map(|&x| x as f64).sum::<f64>() / per_frame as f64).collect();
        let (lo, hi) = fm.iter().fold((f64::MAX, f64::MIN), |(a, b), &x| (a.min(x), b.max(x)));
        say!(
            "frame DC ({name}): first {:.2} last {:.2} min {lo:.2} max {hi:.2} over {} frames (drift = no DC restore, e.g. clamps off)",
            fm[0],
            fm[fm.len() - 1],
            fm.len()
        );
    }
    if sd > 0.2 * all.std.max(1.0) {
        say!("  line means vary a lot relative to the signal: look for clamp steps or blanked lines");
    }
}

/// Strongest non-DC spectral peak of the first frame; returns it in cycles/sample.
fn spectrum(ch: &[u16], cx: usize, frame_len: usize, rate: Option<f64>, name: &str) -> Result<Option<f64>> {
    let n = frame_len.min(ch.len()).min(1 << 20);
    if n < 1024 {
        return Ok(None);
    }
    let mean = ch[..n].iter().map(|&x| x as f64).sum::<f64>() / n as f64;
    let mut buf: Vec<Complex<f64>> = ch[..n]
        .iter()
        .enumerate()
        .map(|(i, &x)| {
            let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / n as f64).cos();
            Complex::new((x as f64 - mean) * w, 0.0)
        })
        .collect();
    FftPlanner::new().plan_fft_forward(n).process(&mut buf);
    let p: Vec<f64> = buf[..n / 2].iter().map(|c| c.norm_sqr()).collect();
    let mut sorted = p[4..].to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let noise = sorted[sorted.len() / 2].max(1e-30);
    let mut peaks: Vec<usize> = (4..p.len() - 1).filter(|&i| p[i] > p[i - 1] && p[i] >= p[i + 1]).collect();
    peaks.sort_by(|&a, &b| p[b].partial_cmp(&p[a]).unwrap());
    let fmt = |nu: f64| match rate {
        Some(r) => format!("{:.4} MHz", nu * r / 1e6),
        None => format!("{nu:.6} cyc/sample"),
    };
    say!("spectrum ({name}, first {n} samples, Hann): top peaks above median noise");
    for &i in peaks.iter().take(5) {
        say!("  {:>14}  {:+6.1} dB", fmt(interp(&p, i) / n as f64), 10.0 * (p[i] / noise).log10());
    }
    // Per-line artefacts (analog clamp, blanking, DC steps) show up at the line rate and its harmonics.
    let main = peaks.first().map(|&i| p[i]).unwrap_or(1.0);
    let mut spurs = String::new();
    for h in 1..=4 {
        let i = (h as f64 * n as f64 / cx as f64).round() as usize;
        if i + 2 < p.len() {
            let pk = p[i - 2..=i + 2].iter().copied().fold(0.0, f64::max);
            spurs.push_str(&format!(" {}x:{:.0}dBc", h, 10.0 * (pk / main).log10()));
        }
    }
    say!("  line-rate harmonics ({}):{spurs}  (relative to the main peak; clamp/blanking artefacts raise these)", fmt(1.0 / cx as f64));
    Ok(peaks.first().filter(|&&i| p[i] / noise > 100.0).map(|&i| interp(&p, i) / n as f64))
}

fn interp(p: &[f64], i: usize) -> f64 {
    let (a, b, c) = (p[i - 1].ln(), p[i].ln(), p[i + 1].ln());
    let d = a - 2.0 * b + c;
    i as f64 + if d.abs() > 1e-12 { 0.5 * (a - c) / d } else { 0.0 }
}

/// Tone phase at the start of a segment, via a single-bin DFT at `nu` cycles/sample.
fn phase(seg: &[u16], nu: f64) -> (f64, f64) {
    let mean = seg.iter().map(|&x| x as f64).sum::<f64>() / seg.len() as f64;
    let (mut c, mut s) = (0.0, 0.0);
    for (n, &x) in seg.iter().enumerate() {
        let a = 2.0 * PI * nu * n as f64;
        c += (x as f64 - mean) * a.cos();
        s += (x as f64 - mean) * a.sin();
    }
    ((-s).atan2(c), 2.0 * (c * c + s * s).sqrt() / seg.len() as f64)
}

fn wrap(x: f64) -> f64 {
    (x + PI).rem_euclid(2.0 * PI) - PI
}

/// Missing samples at line and frame boundaries, from the phase of a steady tone.
/// If line s+1 starts L+k samples after line s, its phase advances by 2*pi*nu*(L+k).
fn continuity(ch: &[u16], cx: usize, cy: usize, nframes: usize, nu0: f64, rate: Option<f64>, gaps: &[i64]) {
    if cx < 32 || nu0 <= 0.0 || nu0 >= 0.5 {
        return;
    }
    if nu0 * cx as f64 / 2.0 < 2.0 {
        say!(
            "continuity: tone has {:.2} cycles per line, too few for per-line phase; use a tone of >= 4x the line rate (e.g. 0.5-2 MHz)",
            nu0 * cx as f64
        );
        return;
    }
    // Refine nu from the phase advance between the two halves of every line (contiguous by construction).
    let h = cx / 2;
    let halves: Vec<(f64, f64)> = ch
        .chunks_exact(cx)
        .map(|l| {
            let (pa, aa) = phase(&l[..h], nu0);
            let (pb, _) = phase(&l[h..2 * h], nu0);
            (wrap(pb - pa - 2.0 * PI * nu0 * h as f64), aa)
        })
        .collect();
    let mut amps: Vec<f64> = halves.iter().map(|x| x.1).collect();
    amps.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let half_amp_med = amps.get(amps.len() / 2).copied().unwrap_or(0.0);
    let mut acc: Vec<f64> = halves.iter().filter(|x| x.1 > 0.3 * half_amp_med && x.1 > 0.0).map(|x| x.0).collect();
    if acc.len() < 8 || half_amp_med < 0.5 {
        say!("continuity: tone too weak in most lines, skipped");
        return;
    }
    acc.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let nu = nu0 + acc[acc.len() / 2] / (2.0 * PI * h as f64);
    let per_sample = 2.0 * PI * nu;
    let tone = match rate {
        Some(r) => format!("{:.6} MHz", nu * r / 1e6),
        None => format!("{nu:.7} cyc/sample"),
    };

    let lines: Vec<(f64, f64)> = ch.chunks_exact(cx).map(|l| phase(l, nu)).collect();
    let amp_med = {
        let mut a: Vec<f64> = lines.iter().map(|x| x.1).collect();
        a.sort_by(|x, y| x.partial_cmp(y).unwrap());
        a[a.len() / 2]
    };
    let mut in_frame = Vec::new();
    let mut across = Vec::new();
    for i in 0..lines.len().saturating_sub(1) {
        let (p0, a0) = lines[i];
        let (p1, a1) = lines[i + 1];
        if a0 < 0.3 * amp_med || a1 < 0.3 * amp_med {
            continue;
        }
        let k = wrap(p1 - p0 - per_sample * cx as f64) / per_sample;
        let frame_boundary = (i + 1) % cy == 0;
        if frame_boundary {
            let f = (i + 1) / cy;
            if gaps.get(f).copied().unwrap_or(0) == 0 && f < nframes {
                across.push(k);
            }
        } else {
            in_frame.push(k);
        }
    }
    say!(
        "continuity (tone {tone}, amplitude ~{amp_med:.1} codes): samples missing per boundary, ambiguity +/-{:.1}",
        0.5 / nu
    );
    report_k("  line->line inside a frame", &mut in_frame);
    report_k("  last line -> next frame  ", &mut across);
    say!("  ~0 everywhere = contiguous stream; a constant k = k samples lost per boundary (window/blanking gap)");
}

fn report_k(label: &str, k: &mut [f64]) {
    if k.is_empty() {
        say!("{label}: no usable boundaries");
        return;
    }
    k.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let q = |p: f64| k[((k.len() - 1) as f64 * p) as usize];
    say!("{label}: n={:>6} median {:+8.2}  p05 {:+8.2}  p95 {:+8.2}", k.len(), q(0.5), q(0.05), q(0.95));
}

fn read_gaps(dir: &Path) -> Vec<i64> {
    let Ok(s) = fs::read_to_string(dir.join("frames.csv")) else { return Vec::new() };
    let mut lines = s.lines();
    let Some(hdr) = lines.next() else { return Vec::new() };
    let Some(col) = hdr.split(',').position(|c| c == "gap_frames") else { return Vec::new() };
    lines.map(|l| l.split(',').nth(col).and_then(|v| v.parse().ok()).unwrap_or(0)).collect()
}

/// Re-centre every line on mid-scale. Per-line offsets from the analog clamp become invisible to
/// an FM decoder; the samples inside the clamp window itself are not repaired.
fn remove_line_dc(ch: &[u16], cx: usize, bits: u32) -> Vec<u16> {
    let mid = 1i64 << (bits - 1);
    let max = (1i64 << bits) - 1;
    let mut out = Vec::with_capacity(ch.len());
    for l in ch.chunks(cx) {
        let mean = l.iter().map(|&x| x as i64).sum::<i64>() / l.len() as i64;
        out.extend(l.iter().map(|&x| (x as i64 - mean + mid).clamp(0, max) as u16));
    }
    out
}

fn export(dir: &Path, ch: &[u16], bits: u32, name: &str, kind: &str, rate: Option<f64>) -> Result<()> {
    let mut out = Vec::with_capacity(ch.len() * 2);
    match kind {
        "u16" => ch.iter().for_each(|&x| out.extend_from_slice(&x.to_le_bytes())),
        "s16" => ch.iter().for_each(|&x| {
            let v = ((x as i32) << (16 - bits)) - 32_768;
            out.extend_from_slice(&(v as i16).to_le_bytes())
        }),
        _ => bail!("--export takes s16 or u16"),
    }
    let p = dir.join(format!("{name}.{kind}"));
    fs::write(&p, out)?;
    say!(
        "exported {} samples to {} ({}); frame boundaries are NOT verified gapless unless continuity says so",
        ch.len(),
        p.display(),
        rate.map(|r| format!("vhs-decode: -f {:.6} (MHz)", r / 1e6)).unwrap_or_else(|| "rate unknown".into())
    );
    Ok(())
}

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| (h ^ x as u64).wrapping_mul(0x100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, nu: f64, start: usize) -> Vec<u16> {
        (start..start + n).map(|i| (512.0 + 300.0 * (2.0 * PI * nu * i as f64 + 0.3).sin()).round() as u16).collect()
    }

    #[test]
    fn phase_detects_dropped_samples() {
        let (cx, nu) = (720, 0.0371);
        // 4 lines contiguous, then every line skips 13 samples (a blanking gap)
        let mut ch = Vec::new();
        let mut t = 0;
        for l in 0..8 {
            ch.extend(tone(cx, nu, t));
            t += cx + if l >= 3 { 13 } else { 0 };
        }
        let lines: Vec<(f64, f64)> = ch.chunks_exact(cx).map(|l| phase(l, nu)).collect();
        let k: Vec<f64> = lines.windows(2).map(|w| wrap(w[1].0 - w[0].0 - 2.0 * PI * nu * cx as f64) / (2.0 * PI * nu)).collect();
        assert!(k[0].abs() < 0.05 && k[1].abs() < 0.05, "{k:?}");
        assert!((k[4] - 13.0).abs() < 0.05, "{k:?}");
    }

    #[test]
    fn line_dc_removed() {
        let ch: Vec<u16> = (0..40).map(|i| if i < 20 { 100 + (i % 2) * 10 } else { 700 + (i % 2) * 10 }).collect();
        let out = remove_line_dc(&ch, 20, 10);
        assert_eq!(&out[..2], &[507, 517]);
        assert_eq!(&out[20..22], &[507, 517]);
    }

    #[test]
    fn stats_detect_zero_lsbs() {
        let v: Vec<u16> = (0..1000u16).map(|i| (i % 1024) << 6).collect();
        let s = Stats::of(&v);
        assert_eq!(s.zero_lsbs, 6);
    }
}
