//! Analog line-in audio (the card's audio jack) next to the raw video capture: SDK audio capture
//! on a second channel handle in a background thread. Writes `audio.wav` (stereo L0/R0, 32-bit
//! PCM at the reported rate) and `audio.csv` (one row per 192-sample SDK frame with the device
//! timestamp, the same 100 ns clock as `frames.csv`, so audio and RF can be aligned).

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use anyhow::{anyhow, Result};

use super::ks::Event;
use super::sdk::{self, api, check, AudioFrame, AudioSignalStatus, Channel, AUDIO_CHANNELS, AUDIO_SAMPLES_PER_FRAME};
use crate::say;

pub struct Summary {
    pub frames: u64,
    pub sample_rate: u32,
    pub missed: u64,
    pub peak: [u32; 2],
}

pub struct Recorder {
    stop: Arc<AtomicBool>,
    th: Option<JoinHandle<Result<Summary>>>,
}

impl Recorder {
    /// Start recording on SDK channel `index` into `dir`; returns once the SDK capture runs.
    pub fn start(index: i32, dir: PathBuf) -> Result<Recorder> {
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let (tx, rx) = mpsc::channel();
        let th = thread::spawn(move || run(index, dir, st, tx));
        match rx.recv() {
            Ok(Ok(())) => Ok(Recorder { stop, th: Some(th) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(anyhow!("audio thread ended before starting")),
        }
    }

    pub fn stop(mut self) -> Result<Summary> {
        self.stop.store(true, Ordering::Relaxed);
        self.th.take().unwrap().join().map_err(|_| anyhow!("audio thread panicked"))?
    }
}

fn wav_header(w: &mut impl Write, rate: u32, data_bytes: u32) -> std::io::Result<()> {
    let (ch, bits) = (2u16, 32u16);
    w.write_all(b"RIFF")?;
    w.write_all(&(36 + data_bytes).to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16u32.to_le_bytes())?;
    w.write_all(&1u16.to_le_bytes())?;
    w.write_all(&ch.to_le_bytes())?;
    w.write_all(&rate.to_le_bytes())?;
    w.write_all(&(rate * ch as u32 * bits as u32 / 8).to_le_bytes())?;
    w.write_all(&(ch * bits / 8).to_le_bytes())?;
    w.write_all(&bits.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())
}

fn source_name(src: u32) -> &'static str {
    match src >> 8 {
        1 => "HDMI",
        2 => "SDI",
        4 => "line in",
        8 => "mic in",
        _ => "?",
    }
}

fn setup(index: i32) -> Result<(Channel, Event, u64, AudioSignalStatus, u32)> {
    let ch = Channel::open(index)?;
    let mut src = 0u32;
    check(unsafe { (api().MWGetAudioInputSource)(ch.h, &mut src) }, "MWGetAudioInputSource")?;
    let mut st = AudioSignalStatus::default();
    check(unsafe { (api().MWGetAudioSignalStatus)(ch.h, &mut st) }, "MWGetAudioSignalStatus")?;
    let ev = Event::new(false)?;
    let n = unsafe { (api().MWRegisterNotify)(ch.h, ev.0, sdk::NOTIFY_AUDIO_FRAME_BUFFERED | sdk::NOTIFY_AUDIO_SIGNAL_CHANGE) };
    if n == 0 {
        return Err(anyhow!("MWRegisterNotify (audio) failed"));
    }
    check(unsafe { (api().MWStartAudioCapture)(ch.h) }, "MWStartAudioCapture")?;
    Ok((ch, ev, n, st, src))
}

fn run(index: i32, dir: PathBuf, stop: Arc<AtomicBool>, ready: mpsc::Sender<Result<()>>) -> Result<Summary> {
    let (ch, ev, notify, st, src) = match setup(index) {
        Ok(x) => x,
        Err(e) => {
            let _ = ready.send(Err(anyhow!("{e:#}")));
            return Err(e);
        }
    };
    let rate = if st.sample_rate > 0 { st.sample_rate } else { 48000 };
    say!(
        "audio: input source {src:#x} ({}), channel-valid mask {:#x}, {} bit, {} Hz, LPCM {}",
        source_name(src),
        { st.channel_valid },
        st.bits_per_sample,
        { st.sample_rate },
        st.lpcm
    );
    let _ = ready.send(Ok(()));

    let mut wav = BufWriter::new(File::create(dir.join("audio.wav"))?);
    wav_header(&mut wav, rate, 0)?;
    let mut csv = BufWriter::new(File::create(dir.join("audio.csv"))?);
    writeln!(csv, "index,sdk_frame,timestamp_100ns,buffered")?;
    let mut f: Box<AudioFrame> = Box::new(unsafe { std::mem::zeroed() });
    let (mut frames, mut missed, mut bytes) = (0u64, 0u64, 0u64);
    let mut last_idx: Option<u32> = None;
    let mut peak = [0u32; 2];
    while !stop.load(Ordering::Relaxed) {
        if !ev.wait(100) {
            continue;
        }
        let mut bits = 0u64;
        unsafe { (api().MWGetNotifyStatus)(ch.h, notify, &mut bits) };
        if bits & sdk::NOTIFY_AUDIO_SIGNAL_CHANGE != 0 {
            let mut s2 = AudioSignalStatus::default();
            unsafe { (api().MWGetAudioSignalStatus)(ch.h, &mut s2) };
            say!("audio: signal change: mask {:#x}, {} Hz", { s2.channel_valid }, { s2.sample_rate });
        }
        // Drain everything buffered.
        while unsafe { (api().MWCaptureAudioFrame)(ch.h, &mut *f) } == sdk::MW_SUCCEEDED {
            let idx = f.frame;
            if let Some(l) = last_idx {
                let d = idx.wrapping_sub(l);
                if d > 1 && d < 1 << 20 {
                    missed += (d - 1) as u64;
                }
            }
            last_idx = Some(idx);
            writeln!(csv, "{frames},{idx},{},{}", { f.timestamp }, { f.frame_count })?;
            let samples = f.samples;
            for i in 0..AUDIO_SAMPLES_PER_FRAME {
                for (k, c) in [0usize, 4].into_iter().enumerate() {
                    let v = samples[i * AUDIO_CHANNELS + c];
                    peak[k] = peak[k].max((v as i32).unsigned_abs());
                    wav.write_all(&v.to_le_bytes())?;
                }
            }
            bytes += (AUDIO_SAMPLES_PER_FRAME * 2 * 4) as u64;
            frames += 1;
        }
    }
    unsafe {
        (api().MWStopAudioCapture)(ch.h);
        (api().MWUnregisterNotify)(ch.h, notify);
    }
    let mut file = wav.into_inner().map_err(|e| anyhow!("{e}"))?;
    file.seek(SeekFrom::Start(0))?;
    wav_header(&mut file, rate, bytes.min(u32::MAX as u64 - 36) as u32)?;
    csv.flush()?;
    Ok(Summary { frames, sample_rate: rate, missed, peak })
}
