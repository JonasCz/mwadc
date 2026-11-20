//! Command-line interface. Hardware commands run on Windows only; `export` runs anywhere.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::adv7842::{self, Map};

#[derive(Parser)]
#[command(name = "mwadc", version, about = "Raw ADC capture with the Magewell Pro Capture HDMI (see docs/12)")]
pub struct Cli {
    #[command(flatten)]
    pub dev: DeviceOpts,
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Args, Clone, Debug)]
pub struct DeviceOpts {
    /// Card to use, by its rotary-switch number (0-F, the "board" in `mwadc list`).
    /// Required when more than one card is installed, unless --device is given.
    #[arg(long, short = 'b', global = true, value_parser = parse_board)]
    pub board: Option<u8>,
    /// Channel on that card (the Pro Capture HDMI has one: 0)
    #[arg(long, default_value_t = 0, global = true)]
    pub channel: u8,
    /// Alternative to --board: SDK enumeration index, as printed by `mwadc list` in [brackets]
    #[arg(long, short = 'd', global = true, conflicts_with = "board")]
    pub device: Option<i32>,
    /// Path to LibMWCapture.dll (default: $MWADC_SDK_DLL, next to mwadc.exe, then the DLL search path)
    #[arg(long, global = true)]
    pub dll: Option<PathBuf>,
    /// Directory for session output (one sub-directory per run)
    #[arg(long, global = true, default_value = "sessions")]
    pub out_dir: PathBuf,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// List Magewell channels found by the SDK
    List,
    /// Read-only survey: SDK state, ADV7842 registers and map dumps, BAR0
    Probe {
        /// Skip the full 256-byte ADV7842 map dumps
        #[arg(long)]
        no_dumps: bool,
    },
    /// Print signal status and lock-related registers (repeat every N seconds with --watch)
    Status {
        #[arg(long, default_value_t = 0.0)]
        watch: f64,
    },
    /// ADV7842 register access (hidden KS property 0x40000005)
    I2c {
        #[command(subcommand)]
        op: I2cOp,
    },
    /// Read FPGA BAR0 registers (hidden KS property 0x40000006; known-safe offsets only)
    Bar0 {
        #[arg(value_parser = parse_u32)]
        off: u32,
        #[arg(default_value_t = 1)]
        count: u32,
    },
    /// Capture raw ADC samples (no external sync, gapless), then put the card back to normal
    Capture(CaptureArgs),
    /// Put the card back to normal after an interrupted capture
    Reset,
    /// Write each channel of a capture as a continuous sample file for vhs-decode (any OS)
    Export(ExportArgs),
}

#[derive(Subcommand)]
pub enum I2cOp {
    /// Read registers: i2c read cp 0xbf [count]
    Read {
        map: String,
        #[arg(value_parser = parse_u8)]
        reg: u8,
        #[arg(default_value_t = 1)]
        count: usize,
    },
    /// Write registers: i2c write cp 0xbf 0x01 [more bytes...]
    Write {
        map: String,
        #[arg(value_parser = parse_u8)]
        reg: u8,
        #[arg(value_parser = parse_u8, required = true)]
        vals: Vec<u8>,
    },
    /// Dump whole maps (default io cp afe hdmi) to the session directory
    Dump { maps: Vec<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum OnOff {
    On,
    Off,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum CapFormat {
    /// Three channels, 10 bits each (ADC0/1/2)
    Rgb10,
    /// ADC0 only, 16-bit words (10 significant bits); for rates above 100 MSPS
    Y16,
}

#[derive(Args, Clone, Debug)]
pub struct CaptureArgs {
    /// Sample rate, e.g. 40M. The line width is chosen automatically: the widest line
    /// (<= 2048) that gives this rate exactly, or as close as the crystal allows
    #[arg(long, value_parser = parse_hz, default_value = "40M")]
    pub rate: f64,
    /// Seconds to capture
    #[arg(long, default_value_t = 1.0, conflicts_with = "frames")]
    pub seconds: f64,
    /// Frames to capture instead of --seconds
    #[arg(long)]
    pub frames: Option<u32>,
    #[arg(long, value_enum, default_value_t = CapFormat::Rgb10)]
    pub format: CapFormat,
    /// ADV7842 analog clamp. off: clean on every channel, input rests ~22 % up the ADC range;
    /// on: only ADC0 (Component Y) is clean, with its trough held near the bottom (docs/13)
    #[arg(long, value_enum, default_value_t = OnOff::Off)]
    pub clamp: OnOff,
    /// Input of ADC0 (RG10 bits 10-19; the Y16 channel): comp-y, yc-y, cvbs, ainN (1 4 7 9 10 11) or off
    /// (docs/13 §2)
    #[arg(long, default_value = "comp-y")]
    pub adc0: String,
    /// Input of ADC1 (RG10 bits 0-9): comp-y, comp-pr, cvbs, ainN (2 4 5 8 11) or off
    #[arg(long, default_value = "comp-pr")]
    pub adc1: String,
    /// Input of ADC2 (RG10 bits 20-29): comp-y, comp-pr, comp-pb, yc-c, ainN (3 4 5 6 9 12) or off
    #[arg(long, default_value = "comp-pb")]
    pub adc2: String,
    /// Samples per line instead of the automatic choice (<= 2048)
    #[arg(long)]
    pub width: Option<u16>,
    /// Lines per frame (2..=2048; 2048 = largest frame, fewest wake-ups)
    #[arg(long, default_value_t = 2048)]
    pub lines: u16,
    /// Also record the card's analog audio input (audio.wav + audio.csv)
    #[arg(long)]
    pub audio: bool,
    /// Extra ADV7842 writes after the recipe: map:reg=val or map:reg=val/mask (repeatable),
    /// e.g. --set cp:0x73=0xd0 (CP map writes go to the real CP)
    #[arg(long = "set")]
    pub extra: Vec<String>,
}

#[derive(Args, Clone, Debug)]
pub struct ExportArgs {
    /// Session directory containing capture.json and frames.raw
    pub dir: PathBuf,
    /// Sample format: s16 (signed 16-bit, what vhs-decode reads) or u16
    #[arg(long, default_value = "s16")]
    pub kind: String,
    /// Export at most this many frames (default: all)
    #[arg(long)]
    pub max_frames: Option<usize>,
}

impl CaptureArgs {
    pub fn adcs(&self) -> Result<[u8; 3]> {
        let a = [adv7842::parse_ain(&self.adc0)?, adv7842::parse_ain(&self.adc1)?, adv7842::parse_ain(&self.adc2)?];
        adv7842::check_reach(a)?;
        Ok(a)
    }

    pub fn extra(&self) -> Result<Vec<(Map, u8, u8, u8)>> {
        self.extra.iter().map(|s| parse_set(s)).collect()
    }
}

pub fn parse_num(s: &str) -> Result<u64> {
    let t = s.trim().replace('_', "");
    let v = if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        u64::from_str_radix(h, 16)
    } else {
        t.parse()
    };
    v.with_context(|| format!("not a number: '{s}'"))
}

pub fn parse_u8(s: &str) -> Result<u8> {
    u8::try_from(parse_num(s)?).with_context(|| format!("'{s}' does not fit in 8 bits"))
}

/// Rotary switch value: 0-15, decimal or hex digit ("a".."f" accepted).
pub fn parse_board(s: &str) -> Result<u8> {
    let v = if s.len() == 1 { u8::from_str_radix(s, 16)? } else { parse_u8(s)? };
    if v > 15 {
        bail!("board (rotary switch) must be 0-F, got {s}");
    }
    Ok(v)
}

pub fn parse_u32(s: &str) -> Result<u32> {
    u32::try_from(parse_num(s)?).with_context(|| format!("'{s}' does not fit in 32 bits"))
}

/// "40M", "28.636M", "40e6", "1.5k", "40000000".
pub fn parse_hz(s: &str) -> Result<f64> {
    let t = s.trim();
    let (num, mul) = match t.chars().last() {
        Some('M') | Some('m') => (&t[..t.len() - 1], 1e6),
        Some('k') | Some('K') => (&t[..t.len() - 1], 1e3),
        Some('G') | Some('g') => (&t[..t.len() - 1], 1e9),
        _ => (t, 1.0),
    };
    let v: f64 = num.parse().with_context(|| format!("not a frequency: '{s}'"))?;
    if !(v > 0.0) {
        bail!("frequency must be positive: '{s}'");
    }
    Ok(v * mul)
}

/// `map:reg=val` or `map:reg=val/mask`, e.g. `cp:0xbf=0x01`, `io:0x30=0x10/0x10`.
fn parse_set(s: &str) -> Result<(Map, u8, u8, u8)> {
    let (lhs, rhs) = s.split_once('=').with_context(|| format!("--set wants map:reg=val[/mask], got '{s}'"))?;
    let (map, reg) = lhs.split_once(':').with_context(|| format!("--set wants map:reg=val[/mask], got '{s}'"))?;
    let dev = adv7842::parse_dev(map)?;
    let map = Map::from_addr(dev).with_context(|| format!("--set needs a named map, got '{map}'"))?;
    let (val, mask) = match rhs.split_once('/') {
        Some((v, m)) => (parse_u8(v)?, parse_u8(m)?),
        None => (parse_u8(rhs)?, 0xFF),
    };
    if val & !mask != 0 {
        bail!("--set {s}: value has bits outside the mask");
    }
    Ok((map, parse_u8(reg)?, val, mask))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(parse_u8("0xBF").unwrap(), 0xBF);
        assert_eq!(parse_u32("8228").unwrap(), 8228);
        assert_eq!(parse_hz("40M").unwrap(), 40e6);
        assert_eq!(parse_hz("28.63636M").unwrap(), 28_636_360.0);
        assert_eq!(parse_hz("40e6").unwrap(), 40e6);
        assert_eq!(parse_set("cp:0xbf=1").unwrap(), (Map::Cp, 0xBF, 1, 0xFF));
        assert_eq!(parse_set("io:0x30=0x10/0x10").unwrap(), (Map::Io, 0x30, 0x10, 0x10));
        assert!(parse_set("io:0x30=0x90/0x10").is_err());
        assert_eq!(parse_board("1").unwrap(), 1);
        assert_eq!(parse_board("f").unwrap(), 15);
        assert!(parse_board("16").is_err());
    }

    #[test]
    fn cli_parses() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }
}
