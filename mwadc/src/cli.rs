//! Command-line interface. Hardware commands run on Windows only; `plan` and `analyze` run
//! anywhere.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::adv7842::{self, Aa, Clamp, Clock, Gain, Map, Offset, RawConfig};

#[derive(Parser)]
#[command(name = "mwadc", version, about = "Magewell Pro Capture HDMI raw-ADC probing tool (see docs/12)")]
pub struct Cli {
    #[command(flatten)]
    pub dev: DeviceOpts,
    #[command(subcommand)]
    pub cmd: Cmd,
}

#[derive(Args, Clone, Debug)]
pub struct DeviceOpts {
    /// Card to use, by its rotary-switch number (0-F, the "board" in `mwadc list` and the driver).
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
    /// I2C channel field of the hidden KS property (0 on the Pro Capture HDMI, checked by `probe`)
    #[arg(long, default_value_t = 0, global = true)]
    pub i2c_channel: u32,
    /// Log register writes without performing them
    #[arg(long, global = true)]
    pub dry_run: bool,
    /// Allow BAR0 access outside the known-safe offsets (a bad offset can crash Windows)
    #[arg(long, global = true)]
    pub unsafe_bar0: bool,
    /// Directory for session output (one sub-directory per run)
    #[arg(long, global = true, default_value = "sessions")]
    pub out_dir: PathBuf,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// List Magewell channels found by the SDK
    List,
    /// Read-only survey: SDK state, ADV7842 registers and map dumps, BAR0 blocks, driver registry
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
    /// Select the video input source (hdmi, component, cvbs, yc) and input scanning
    Input {
        source: String,
        #[arg(long)]
        scan: Option<OnOff>,
    },
    /// ADV7842 register access via hidden KS property 0x40000005
    I2c {
        #[command(subcommand)]
        op: I2cOp,
    },
    /// Scan 8-bit I2C addresses for ones nothing answers on (Q30): reads register 0 of each
    I2cScan {
        /// FROM,TO (8-bit write addresses; even)
        #[arg(long, default_value = "0x40,0x7E")]
        range: String,
    },
    /// Fake the Component lock by moving ADV7842 I2C maps (docs/11 §19, Q29)
    MapAlias {
        #[command(subcommand)]
        op: AliasOp,
    },
    /// FPGA BAR0 register access via hidden KS property 0x40000006
    Bar0 {
        #[command(subcommand)]
        op: Bar0Op,
    },
    /// Free-run clock settings for a sample rate (no hardware needed)
    Plan {
        /// Samples per line (= capture window width = PLL_DIV_RATIO)
        #[arg(long, default_value_t = 720)]
        width: u16,
        #[arg(long, default_value_t = 480)]
        lines: u16,
        /// Target rates, e.g. 28.636M 40M 40e6
        #[arg(value_parser = parse_hz, default_values = ["28.63636M", "35.795454M", "40M", "50M", "64M"])]
        rates: Vec<f64>,
    },
    /// Apply the raw-ADC register recipe only (no capture)
    Raw(RawArgs),
    /// Route D: an HDMI source keeps the driver locked, the ADCs are captured raw
    HdmiDonor(HdmiDonorArgs),
    /// Prime once with a donor, remove it, keep the FPGA input writer running
    PrimeHold(PrimeHoldArgs),
    /// No donor: free-run the ADV7842 and restart the FPGA writer from recorded registers
    DonorFree(DonorFreeArgs),
    /// Capture by explicit framestore slot with whatever is configured now
    Capture(CaptureArgs),
    /// Undo the register writes recorded in a session's journal.json
    Restore {
        journal: PathBuf,
        /// Re-select this input afterwards so the driver re-initialises the ADV7842
        #[arg(long)]
        reselect: Option<String>,
    },
    /// Analyse a capture session directory (any OS)
    Analyze(AnalyzeArgs),
    /// Driver settings under HKLM\SYSTEM\CurrentControlSet\Services\ProCapture
    Registry {
        #[command(subcommand)]
        op: RegOp,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub enum OnOff {
    On,
    Off,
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
    /// Time N I2C writes of IO 0x30 (rewrites its current value, so nothing changes) and N device-time reads:
    /// how fast and how regular a re-centring pulse can be issued
    Bench {
        #[arg(default_value_t = 500)]
        count: usize,
    },
}

#[derive(Subcommand)]
pub enum AliasOp {
    /// RAM test, no lock involved: move the CP map and the EDID map, test the EDID RAM at the
    /// CP's old address, put both back
    Test(AliasTestArgs),
    /// Select Component, apply the raw recipe, alias the maps with fake STDI readbacks, wait for
    /// the driver to lock and optionally capture. The alias stays in place afterwards
    Lock(AliasLockArgs),
    /// Put the CP and EDID maps back at their default addresses (IO 0xFD / 0xFA)
    Reset {
        /// Also empty the driver's stored custom timing list (set by `lock --full-frame`)
        #[arg(long)]
        clear_timings: bool,
    },
}

#[derive(Args, Clone, Debug)]
pub struct AliasTestArgs {
    /// 8-bit address to move the CP map to; must not answer (checked first, see `i2c-scan`)
    #[arg(long, default_value = "0x46", value_parser = parse_u8)]
    pub cp_new: u8,
    /// Also write a 0..255 ramp over the whole EDID map and read it back
    #[arg(long)]
    pub full: bool,
    /// Go ahead even if something answers at --cp-new
    #[arg(long)]
    pub force: bool,
}

#[derive(Args, Clone, Debug)]
pub struct AliasLockArgs {
    #[command(flatten)]
    pub raw: RawOpts,
    #[command(flatten)]
    pub cap: CaptureOpts,
    /// 8-bit address to move the CP map to; must not answer
    #[arg(long, default_value = "0x46", value_parser = parse_u8)]
    pub cp_new: u8,
    /// Go ahead even if something answers at --cp-new
    #[arg(long)]
    pub force: bool,
    /// Target sample rate (free-run: line = capture width)
    #[arg(long, value_parser = parse_hz, default_value = "40M")]
    pub rate: f64,
    /// Samples per line = capture window width = PLL_DIV_RATIO
    #[arg(long, default_value_t = 720)]
    pub width: u16,
    /// Lines per frame, for the real CP and for the fake STDI readback (2..=2048)
    #[arg(long, default_value_t = 480)]
    pub lines: u16,
    /// Seconds to wait for the driver to lock
    #[arg(long, default_value_t = 15.0)]
    pub wait_lock: f64,
    /// Do not send MWSetCustomVideoTiming when the fake signal is reported UNSUPPORTED
    #[arg(long)]
    pub no_custom_timing: bool,
    /// Send a custom timing x=0 y=0 cx=cxTotal=--width cy=--lines before the alias, so the driver's
    /// window covers every sample of every line (its table mode for 480 lines starts at y=3 and loses 3 lines per frame)
    #[arg(long)]
    pub full_frame: bool,
    /// Frame rate to put in the fake STDI readback instead of the real one (CH1_FCL is 13 bits, so
    /// frames longer than 73 ms, e.g. 2048x2048 at 40 MSPS, need a faster fake rate such as 14)
    #[arg(long)]
    pub fake_hz: Option<f64>,
    /// Seconds to watch lock state and register persistence after locking
    #[arg(long, default_value_t = 3.0)]
    pub observe: f64,
}

#[derive(Subcommand)]
pub enum Bar0Op {
    Read {
        #[arg(value_parser = parse_u32)]
        off: u32,
        #[arg(default_value_t = 1)]
        count: u32,
    },
    Write {
        #[arg(value_parser = parse_u32)]
        off: u32,
        #[arg(value_parser = parse_u32)]
        val: u32,
    },
    /// Save the capture-block registers (0x2020..0x2078) and signal geometry to a JSON file
    Save { file: PathBuf },
    /// Write capture-block registers from a JSON file (control word last)
    Load {
        file: PathBuf,
        /// Move the capture window to start at x=0, y=0 (same size)
        #[arg(long)]
        window_zero: bool,
    },
}

#[derive(Subcommand)]
pub enum RegOp {
    /// List all values under the service key
    List {
        #[arg(long, default_value_t = 4)]
        depth: usize,
    },
    /// Set a DWORD value (needs admin; applies at next device start)
    Set {
        name: String,
        #[arg(value_parser = parse_u32)]
        value: u32,
        /// Sub-key below the service key, e.g. "Pro Capture HDMI\Board 0, Channel 0" (see `registry list`)
        #[arg(long, default_value = "")]
        key: String,
    },
}

/// The ADV7842 raw-mode recipe (doc 11 §7 common register set).
#[derive(Args, Clone, Debug)]
pub struct RawOpts {
    /// ADC0 input: comp-y, comp-pb, comp-pr, cvbs, yc-y, yc-c, ainN, off, keep
    #[arg(long, default_value = "comp-y")]
    pub adc0: String,
    /// ADC1 input (see --adc0)
    #[arg(long, default_value = "comp-pb")]
    pub adc1: String,
    /// ADC2 input (see --adc0)
    #[arg(long, default_value = "comp-pr")]
    pub adc2: String,
    /// Digital fine clamp: manual0 (subtract nothing), auto, freeze, keep, or A,B,C (12-bit)
    #[arg(long, default_value = "manual0")]
    pub clamp: String,
    /// CP digital gain: unity (0x100 = 1.0), keep, or A,B,C (10-bit)
    #[arg(long, default_value = "unity")]
    pub gain: String,
    /// CP output offsets: mid (A=0x200, B=C=0x300: all channels near mid-scale), keep, or A,B,C (10-bit;
    /// B/C are centred on 0x200)
    #[arg(long, default_value = "mid")]
    pub offset: String,
    /// Anti-alias filters on ADC0-2: off, on, keep
    #[arg(long, default_value = "off")]
    pub aa: String,
    /// IO 0x02 (colour space): 0x12 = RGB full range in, RGB out, i.e. CSC pass-through; or keep
    #[arg(long, default_value = "0x12")]
    pub io02: String,
    /// Leave DATA_BLANK_EN as the driver set it (default: clear it so blanking carries samples)
    #[arg(long)]
    pub keep_blanking: bool,
    /// Do not set DPP_BYPASS_EN
    #[arg(long)]
    pub no_dpp_bypass: bool,
    /// Do not switch the CP to graphics mode on the ADCs (IO 0x00/0x01)
    #[arg(long)]
    pub no_graphics: bool,
    /// Analog voltage clamp window START,DURATION in CP clock units (UG-206 CP_ANVC_POS_*,
    /// "New Clamping Scheme"). Untested: e.g. 8191,1 to try to push the window off the line
    #[arg(long)]
    pub anvc: Option<String>,
    /// Analog voltage clamps (IO 0x30[7], ADV7604 VOLTAGE_CLAMP_EN): on, off, keep. Untested on the
    /// ADV7842; with it off nothing holds the input DC level, so watch the drift (docs/12 §4.1)
    #[arg(long, default_value = "keep")]
    pub voltage_clamp: String,
    /// Current clamps (IO 0x30[3], ADV7604 CURRENT_CLAMP_EN): on, off, keep
    #[arg(long, default_value = "keep")]
    pub current_clamp: String,
    /// Extra writes applied last: map:reg=val, or map:reg=val/mask to change only the mask bits,
    /// e.g. --set cp:0x6c=0xe0, --set io:0x30=0x10/0x10 (repeatable)
    #[arg(long = "set")]
    pub extra: Vec<String>,
    /// Re-apply the recipe whenever the driver overwrites it
    #[arg(long)]
    pub reapply: bool,
    /// With --voltage-clamp off: every EVERY seconds switch the voltage clamp on for HOLD ms to
    /// re-centre the input's DC level, e.g. 2,2 (each pulse is logged with the device time)
    #[arg(long)]
    pub recenter: Option<String>,
}

impl RawOpts {
    pub fn recenter(&self) -> Result<Option<(std::time::Duration, std::time::Duration)>> {
        let Some(s) = &self.recenter else { return Ok(None) };
        let (every, hold) = s.split_once(',').context("--recenter wants EVERY_S,HOLD_MS")?;
        let every: f64 = every.parse().context("--recenter EVERY_S")?;
        let hold: f64 = hold.parse().context("--recenter HOLD_MS")?;
        if !(every >= 0.1) || !(0.0..=50.0).contains(&hold) {
            bail!("--recenter: EVERY_S must be >= 0.1 and HOLD_MS 0..50");
        }
        if self.voltage_clamp != "off" {
            bail!("--recenter only makes sense with --voltage-clamp off");
        }
        Ok(Some((std::time::Duration::from_secs_f64(every), std::time::Duration::from_secs_f64(hold / 1e3))))
    }
}

impl RawOpts {
    pub fn config(&self, clock: Clock) -> Result<RawConfig> {
        Ok(RawConfig {
            adc: [adv7842::parse_ain(&self.adc0)?, adv7842::parse_ain(&self.adc1)?, adv7842::parse_ain(&self.adc2)?],
            to_graphics: !self.no_graphics,
            io02: if self.io02 == "keep" { None } else { Some(parse_u8(&self.io02)?) },
            clear_data_blank: !self.keep_blanking,
            dpp_bypass: !self.no_dpp_bypass,
            aa: match self.aa.as_str() {
                "off" => Aa::Off,
                "on" => Aa::On,
                "keep" => Aa::Keep,
                x => bail!("--aa takes off|on|keep, got {x}"),
            },
            clamp: match self.clamp.as_str() {
                "manual0" => Clamp::Manual([0; 3]),
                "auto" => Clamp::Auto,
                "freeze" => Clamp::Freeze,
                "keep" => Clamp::Keep,
                x => Clamp::Manual(triple(x, 0xFFF).context("--clamp")?),
            },
            gain: match self.gain.as_str() {
                "unity" => Gain::Manual([0x100; 3]),
                "keep" => Gain::Keep,
                x => Gain::Manual(triple(x, 0x3FF).context("--gain")?),
            },
            offset: match self.offset.as_str() {
                "mid" => Offset::Manual(adv7842::OFFSET_MID),
                "keep" => Offset::Keep,
                x => Offset::Manual(triple(x, 0x3FF).context("--offset")?),
            },
            clock,
            anvc: match &self.anvc {
                None => None,
                Some(s) => {
                    let (a, b) = s.split_once(',').context("--anvc wants START,DURATION")?;
                    let start = parse_num(a)?;
                    if start > 0x1FFF {
                        bail!("--anvc start must be <= 8191");
                    }
                    Some((start as u16, parse_u8(b)?))
                }
            },
            voltage_clamp: on_off_keep(&self.voltage_clamp).context("--voltage-clamp")?,
            current_clamp: on_off_keep(&self.current_clamp).context("--current-clamp")?,
            extra: self.extra.iter().map(|s| parse_set(s)).collect::<Result<_>>()?,
        })
    }
}

/// How the ADV7842 sample clock is made.
#[derive(Args, Clone, Debug)]
pub struct ClockOpts {
    /// keep, line-locked (PLL on the donor's HS), freerun-match (crystal, donor's line rate),
    /// freerun-gapless (crystal, line = capture width, needs --rate)
    #[arg(long, default_value = "freerun-gapless")]
    pub clock: String,
    /// Target sample rate for freerun-gapless, e.g. 40M
    #[arg(long, value_parser = parse_hz, default_value = "40M")]
    pub rate: f64,
}

#[derive(Args, Clone, Debug)]
pub struct CaptureOpts {
    /// Frames to capture
    #[arg(long, default_value_t = 32)]
    pub frames: u32,
    /// Also record the card's analog audio input during the capture (audio.wav + audio.csv)
    #[arg(long)]
    pub audio: bool,
    /// Pixel format: rgb10 (3 ch x 10 bit), y16 (channel A), rgb24, bgra, grey ...
    #[arg(long, default_value = "rgb10")]
    pub format: String,
    /// Colour format given to the SDK for input and output: auto (rgb for 3-channel formats,
    /// yuv601 for y16/grey), rgb, yuv601, yuv709, keep
    #[arg(long, default_value = "auto")]
    pub color: String,
    /// Quantization range: full, limited, keep
    #[arg(long, default_value = "full")]
    pub quant: String,
    /// Capture size WxH (default: from the signal status / template)
    #[arg(long)]
    pub size: Option<String>,
    /// Read only the newest slot each time instead of every slot in order
    #[arg(long)]
    pub newest_only: bool,
    /// Stop if no new frame arrives for this many seconds
    #[arg(long, default_value_t = 3.0)]
    pub stall: f64,
    /// Skip the analysis printed after capturing
    #[arg(long)]
    pub no_analyze: bool,
    /// Tone frequency on the input, for the continuity check (e.g. 1M)
    #[arg(long, value_parser = parse_hz)]
    pub tone: Option<f64>,
}

#[derive(Args, Clone, Debug)]
pub struct RawArgs {
    #[command(flatten)]
    pub raw: RawOpts,
    /// keep, line-locked:PLLDIV, freerun:WIDTH,LINES,RATE (e.g. freerun:720,480,40M)
    #[arg(long, default_value = "keep")]
    pub clock: String,
}

#[derive(Args, Clone, Debug)]
pub struct HdmiDonorArgs {
    #[command(flatten)]
    pub raw: RawOpts,
    #[command(flatten)]
    pub clock: ClockOpts,
    #[command(flatten)]
    pub cap: CaptureOpts,
    /// Seconds to wait for the HDMI source to lock
    #[arg(long, default_value_t = 10.0)]
    pub wait_lock: f64,
    /// Seconds to watch lock state and register persistence before capturing
    #[arg(long, default_value_t = 3.0)]
    pub observe: f64,
    /// Move the FPGA capture window to x=0, y=0 (implied by freerun-gapless)
    #[arg(long)]
    pub window_zero: bool,
    /// Undo all writes and re-select HDMI at the end
    #[arg(long)]
    pub restore: bool,
}

#[derive(Args, Clone, Debug)]
pub struct PrimeHoldArgs {
    #[command(flatten)]
    pub raw: RawOpts,
    #[command(flatten)]
    pub cap: CaptureOpts,
    /// Target sample rate (the ADV7842 free-runs; line = primed capture width)
    #[arg(long, value_parser = parse_hz, default_value = "40M")]
    pub rate: f64,
    /// Seconds to wait for the donor to be removed
    #[arg(long, default_value_t = 60.0)]
    pub wait_removal: f64,
    /// Do not wait for donor removal (keep the donor connected; tests the register path only)
    #[arg(long)]
    pub keep_donor: bool,
}

#[derive(Args, Clone, Debug)]
pub struct DonorFreeArgs {
    #[command(flatten)]
    pub raw: RawOpts,
    #[command(flatten)]
    pub cap: CaptureOpts,
    /// Capture-block registers recorded earlier (prime.json from prime-hold, or `bar0 save`)
    #[arg(long)]
    pub template: Option<PathBuf>,
    /// No recording: reuse the current BAR0 values, force the window to WIDTHxHEIGHT and set
    /// the enable bit. A long shot (the control word format is unknown), see docs/12.
    #[arg(long)]
    pub synthesize: bool,
    /// Target sample rate (line = template width)
    #[arg(long, value_parser = parse_hz, default_value = "40M")]
    pub rate: f64,
}

#[derive(Args, Clone, Debug)]
pub struct CaptureArgs {
    #[command(flatten)]
    pub cap: CaptureOpts,
    /// Nominal sample rate to record in capture.json
    #[arg(long, value_parser = parse_hz)]
    pub rate: Option<f64>,
    /// Rewrite this BAR0 control word whenever it reads 0 (prime-and-hold watchdog)
    #[arg(long, value_parser = parse_u32)]
    pub hold_ctrl: Option<u32>,
}

#[derive(Args, Clone, Debug)]
pub struct AnalyzeArgs {
    /// Session directory containing capture.json and frames.raw
    pub dir: PathBuf,
    /// Field to analyse in depth (index into the format's fields, e.g. 0 = lo10 for rgb10;
    /// default: the field with the largest spread)
    #[arg(long)]
    pub field: Option<usize>,
    /// Tone frequency fed to the input (default: strongest spectral peak)
    #[arg(long, value_parser = parse_hz)]
    pub tone: Option<f64>,
    /// Sample rate override
    #[arg(long, value_parser = parse_hz)]
    pub rate: Option<f64>,
    /// Write every field as a continuous sample file: s16 (vhs-decode input) or u16
    #[arg(long)]
    pub export: Option<String>,
    /// Before exporting, subtract each CP line's mean (removes per-line offsets left by the
    /// ADV7842's analog clamp; only valid for signals with no content near DC, like FM RF)
    #[arg(long)]
    pub line_dc: bool,
    #[arg(long, default_value_t = 16)]
    pub max_frames: usize,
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

pub fn parse_size(s: &str) -> Result<(usize, usize)> {
    let (w, h) = s.split_once(['x', 'X']).with_context(|| format!("size must be WxH, got '{s}'"))?;
    Ok((w.parse()?, h.parse()?))
}

fn on_off_keep(s: &str) -> Result<Option<bool>> {
    Ok(match s {
        "on" => Some(true),
        "off" => Some(false),
        "keep" => None,
        x => bail!("expected on, off or keep, got {x}"),
    })
}

fn triple(s: &str, max: u64) -> Result<[u16; 3]> {
    let v: Vec<u64> = s.split(',').map(parse_num).collect::<Result<_>>()?;
    let v: [u64; 3] = match v.len() {
        1 => [v[0]; 3],
        3 => [v[0], v[1], v[2]],
        _ => bail!("expected one value or A,B,C, got '{s}'"),
    };
    if v.iter().any(|&x| x > max) {
        bail!("values in '{s}' exceed {max:#x}");
    }
    Ok([v[0] as u16, v[1] as u16, v[2] as u16])
}

/// `map:reg=val`, e.g. `cp:0xbf=0x01`.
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

/// `keep`, `line-locked:PLLDIV`, `freerun:WIDTH,LINES,RATE` for the `raw` command.
pub fn parse_clock_spec(s: &str) -> Result<(Clock, Option<f64>)> {
    if s == "keep" {
        return Ok((Clock::Keep, None));
    }
    if let Some(d) = s.strip_prefix("line-locked:") {
        return Ok((Clock::LineLocked { pll_div: parse_num(d)? as u16 }, None));
    }
    if let Some(r) = s.strip_prefix("freerun:") {
        let p: Vec<&str> = r.split(',').collect();
        if p.len() != 3 {
            bail!("freerun:WIDTH,LINES,RATE");
        }
        let plan = crate::timing::plan_freerun(p[0].parse()?, p[1].parse()?, parse_hz(p[2])?)?;
        crate::say!("clock plan: {}", plan.describe());
        return Ok((Clock::FreeRun { pll_div: plan.pll_div, fr_ll: plan.fr_ll, lines: plan.lines }, Some(plan.sample_rate_hz)));
    }
    bail!("--clock takes keep, line-locked:PLLDIV or freerun:WIDTH,LINES,RATE")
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
        assert_eq!(parse_size("720x480").unwrap(), (720, 480));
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
