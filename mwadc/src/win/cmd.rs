//! Hardware commands. `capture` runs the whole capture sequence (docs/11 §3) and always puts the
//! card back afterwards; `reset` does the same clean-up after an interrupted run.

use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use super::capture::{self, Spec};
use super::ks::KsDevice;
use super::sdk::{self, api, Channel, CustomTiming, Instance, VideoSignalStatus};
use crate::adv7842::{self, Map, Recipe};
use crate::alias::FakeSync;
use crate::bus::{self, RegBus};
use crate::cli::*;
use crate::fourcc::Format;
use crate::session::{hexdump, Session};
use crate::timing::{self, ClockPlan};
use crate::{say, stopped};

/// Where the real CP map goes while the EDID RAM stands in for it at 0x44 (no NACKs on this bus,
/// so free addresses cannot be probed; 0x46 is no ADV7842 default and worked on the cards).
const CP_NEW: u8 = 0x46;
const IO_EDID_ADDR: u8 = 0xFA;
const IO_CP_ADDR: u8 = 0xFD;

pub fn dispatch(o: &DeviceOpts, cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::List => list(o),
        Cmd::Probe { no_dumps } => probe(o, no_dumps),
        Cmd::Status { watch } => status(o, watch),
        Cmd::I2c { op } => i2c(o, op),
        Cmd::Bar0 { off, count } => bar0(o, off, count),
        Cmd::Capture(a) => capture_cmd(o, a),
        Cmd::Reset => reset(o),
        Cmd::Export(_) => unreachable!("handled in main"),
    }
}

/// Open SDK channel + our own KS handle. Field order is drop order: the SDK instance goes last.
struct Ctx {
    ch: Channel,
    ks: KsDevice,
    _inst: Instance,
}

impl Ctx {
    fn open(o: &DeviceOpts) -> Result<Ctx> {
        let inst = Instance::init(o.dll.as_deref())?;
        let ch = Channel::open(select_channel(o)?)?;
        let ks = KsDevice::open(&ch.path)?;
        let ci = ch.info()?;
        say!("card: [{}] board {:X} channel {}, serial {}", ch.index, ci.board_index, ci.channel_index, sdk::cstr(&ci.board_serial));
        Ok(Ctx { ch, ks, _inst: inst })
    }
}

// ---------------------------------------------------------------- list / probe / status

fn list(o: &DeviceOpts) -> Result<()> {
    let _inst = Instance::init(o.dll.as_deref())?;
    let (a, b, c) = sdk::version();
    say!("LibMWCapture {a}.{b}.{c} ({})", api().path.display());
    list_channels()
}

/// Resolve --board/--channel (rotary switch) or --device (enumeration index) to an SDK index.
fn select_channel(o: &DeviceOpts) -> Result<i32> {
    let n = sdk::channel_count();
    let infos: Vec<(i32, u8, u8)> =
        (0..n).filter_map(|i| sdk::channel_info_by_index(i).ok().map(|ci| (i, ci.board_index, ci.channel_index))).collect();
    let listing = || infos.iter().map(|(i, b, c)| format!("[{i}] board {b:X} channel {c}")).collect::<Vec<_>>().join(", ");
    if let Some(b) = o.board {
        return infos
            .iter()
            .find(|&&(_, bb, cc)| bb == b && cc == o.channel)
            .map(|&(i, ..)| i)
            .with_context(|| format!("no channel with board {b:X} channel {}; found: {}", o.channel, listing()));
    }
    if let Some(d) = o.device {
        return Ok(d);
    }
    match infos.len() {
        0 => bail!("no Magewell channels found"),
        1 => Ok(infos[0].0),
        _ => bail!("{} channels found ({}); choose one with --board <rotary switch> (or --device <index>)", infos.len(), listing()),
    }
}

fn list_channels() -> Result<()> {
    let n = sdk::channel_count();
    say!("{n} channel(s)");
    for i in 0..n {
        let ci = sdk::channel_info_by_index(i)?;
        say!(
            "  [{i}] board {:X} (rotary switch) channel {}: {} (product {:#x}, rev {}), serial {}, firmware {:#x}, driver {:#x}",
            ci.board_index,
            ci.channel_index,
            sdk::cstr(&ci.product_name),
            { ci.product_id },
            ci.hardware_version as char,
            sdk::cstr(&ci.board_serial),
            { ci.firmware_version },
            { ci.driver_version }
        );
    }
    Ok(())
}

fn describe_signal(s: &VideoSignalStatus) -> String {
    let pclk = timing::pixel_clock_hz(s.cx_total, s.cy_total, s.frame_duration, s.interlaced != 0);
    format!(
        "{} active {}x{} at ({},{}) total {}x{}, frame {:.3} Hz, pixel clock {:.3} MHz",
        sdk::state_name(s.state),
        { s.cx },
        { s.cy },
        { s.x },
        { s.y },
        { s.cx_total },
        { s.cy_total },
        if s.frame_duration > 0 { 1e7 / s.frame_duration as f64 } else { 0.0 },
        pclk / 1e6
    )
}

fn sdk_state(ch: &Channel) -> Result<()> {
    let ci = ch.info()?;
    say!("product {} ({:#x}), serial {}", sdk::cstr(&ci.product_name), { ci.product_id }, sdk::cstr(&ci.board_serial));
    if ci.product_id != 0x104 {
        say!("  note: this tool targets the Pro Capture HDMI (product 0x104)");
    }
    let srcs: Vec<String> = ch.input_sources()?.into_iter().map(sdk::input_name).collect();
    say!("inputs offered: {}", srcs.join(", "));
    say!("current input {}, input scan {}", sdk::input_name(ch.input_source()?), ch.input_scan()?);
    let sig = ch.signal()?;
    if sig.state > 0 {
        say!("signal: {}", describe_signal(&sig));
    } else {
        say!("signal: none");
    }
    let bi = ch.buffer_info()?;
    say!("framestore: {} slots", { bi.max_frames });
    say!("custom timings stored: {}", ch.custom_timing_count()?);
    if let Ok(t) = ch.temperature() {
        say!("core temperature: {:.1} C", t as f64 / 10.0);
    }
    Ok(())
}

fn i2c_sanity(ks: &mut KsDevice) -> Result<()> {
    let mut b = [0u8; 14];
    ks.i2c_read(Map::Io.addr(), 0xF1, &mut b).context("reading IO 0xF1.. (hidden I2C property)")?;
    let mut ok = 0;
    let mut rows = Vec::new();
    for m in Map::ALL {
        if let Some(r) = m.io_addr_reg() {
            let got = b[(r - 0xF1) as usize];
            ok += (got == m.addr()) as u32;
            rows.push(format!("{}={:#04x}{}", m.name(), got, if got == m.addr() { "" } else { "(!)" }));
        }
    }
    say!("ADV7842 map addresses: {} [{ok}/11 at the defaults]", rows.join(" "));
    if b[(IO_CP_ADDR - 0xF1) as usize] == CP_NEW {
        say!("  the CP map is moved: an interrupted capture left the card in capture mode; run `mwadc reset`");
    }
    Ok(())
}

fn print_watch_regs(ks: &mut KsDevice) {
    say!("ADV7842 key registers:");
    for &(m, r, what) in adv7842::WATCH {
        match ks.rd(m, r) {
            Ok(v) => say!("  {:<4} {r:#04x} = {v:#04x}  {what}", m.name()),
            Err(e) => say!("  {:<4} {r:#04x} = ?  ({e:#})", m.name()),
        }
    }
}

fn read_map(ks: &mut KsDevice, dev8: u8) -> Result<Vec<u8>> {
    let mut v = vec![0u8; 256];
    for chunk in 0..4 {
        ks.i2c_read(dev8, (chunk * 64) as u8, &mut v[chunk * 64..chunk * 64 + 64])?;
    }
    Ok(v)
}

fn dump_maps(ks: &mut KsDevice, s: &Session, maps: &[Map]) {
    for &m in maps {
        match read_map(ks, m.addr()) {
            Ok(v) => {
                let _ = s.write_bytes(&format!("adv7842_{}.bin", m.name()), &v);
                let _ = s.write_bytes(&format!("adv7842_{}.txt", m.name()), hexdump(0, &v).as_bytes());
            }
            Err(e) => say!("  dump of {} failed: {e:#}", m.name()),
        }
    }
    say!("ADV7842 map dumps written to {}", s.dir.display());
}

fn bar0_survey(ks: &mut KsDevice) {
    say!("BAR0:");
    let named: &[(u32, &str)] = &[
        (0x08, "product id (0x104 = Pro Capture HDMI)"),
        (0x18, "PCIe link status"),
        (0x28, "on-board memory size"),
        (0x3C, "reference clock frequency"),
        (0x2020, "capture control (0 idle, 0x3 writing)"),
    ];
    for &(off, what) in named {
        match ks.bar0_read(off) {
            Ok(v) => say!("  {off:#06x} = {v:#010x}  {what}"),
            Err(e) => say!("  {off:#06x} = ?  ({e:#})"),
        }
    }
}

fn probe(o: &DeviceOpts, no_dumps: bool) -> Result<()> {
    let s = Session::create(&o.out_dir, "probe")?;
    let mut c = Ctx::open(o)?;
    let (a, b, v) = sdk::version();
    say!("LibMWCapture {a}.{b}.{v} ({})", api().path.display());
    list_channels()?;
    say!("");
    sdk_state(&c.ch)?;
    say!("");
    i2c_sanity(&mut c.ks)?;
    print_watch_regs(&mut c.ks);
    if !no_dumps {
        dump_maps(&mut c.ks, &s, &[Map::Io, Map::Cp, Map::Afe, Map::Hdmi, Map::Sdp]);
    }
    say!("");
    bar0_survey(&mut c.ks);
    Ok(())
}

fn status_line(c: &mut Ctx) -> String {
    let st = c.ch.signal().map(|s| sdk::state_name(s.state)).unwrap_or("?");
    let r = |ks: &mut KsDevice, dev: u8, reg: u8| ks.rd_raw(dev, reg).map(|v| format!("{v:02x}")).unwrap_or_else(|_| "??".into());
    let cp = c.ks.rd_raw(Map::Io.addr(), IO_CP_ADDR).unwrap_or(Map::Cp.addr());
    let ff = r(&mut c.ks, cp, 0xFF);
    let io30 = r(&mut c.ks, Map::Io.addr(), 0x30);
    let ctrl = c.ks.bar0_read(0x2020).map(|v| format!("{v:#x}")).unwrap_or_else(|_| "?".into());
    format!("state {st} | CP at {cp:#04x}, CP FF {ff} (free-run = bit 4) | IO 30 {io30} (clamp = bit 7) | capture ctrl {ctrl}")
}

fn status(o: &DeviceOpts, watch: f64) -> Result<()> {
    let mut c = Ctx::open(o)?;
    sdk_state(&c.ch)?;
    loop {
        say!("{}", status_line(&mut c));
        if watch <= 0.0 || stopped() {
            return Ok(());
        }
        sleep(Duration::from_secs_f64(watch));
    }
}

// ---------------------------------------------------------------- raw register access

fn i2c(o: &DeviceOpts, op: I2cOp) -> Result<()> {
    let mut c = Ctx::open(o)?;
    match op {
        I2cOp::Read { map, reg, count } => {
            let dev = adv7842::parse_dev(&map)?;
            let mut b = vec![0u8; count];
            c.ks.i2c_read(dev, reg, &mut b)?;
            say!("{} ({dev:#04x})", adv7842::dev_name(dev));
            say!("{}", hexdump(reg as u32, &b).trim_end());
        }
        I2cOp::Write { map, reg, vals } => {
            let dev = adv7842::parse_dev(&map)?;
            let mut before = vec![0u8; vals.len()];
            c.ks.i2c_read(dev, reg, &mut before)?;
            c.ks.i2c_write(dev, reg, &vals)?;
            say!("{} {reg:#04x}: {before:02x?} -> {vals:02x?}", adv7842::dev_name(dev));
        }
        I2cOp::Dump { maps } => {
            let s = Session::create(&o.out_dir, "i2c-dump")?;
            let maps: Vec<Map> = if maps.is_empty() {
                vec![Map::Io, Map::Cp, Map::Afe, Map::Hdmi]
            } else {
                maps.iter()
                    .map(|m| adv7842::parse_dev(m).and_then(|d| Map::from_addr(d).context("dump takes map names")))
                    .collect::<Result<_>>()?
            };
            dump_maps(&mut c.ks, &s, &maps);
        }
    }
    Ok(())
}

fn bar0(o: &DeviceOpts, off: u32, count: u32) -> Result<()> {
    let mut c = Ctx::open(o)?;
    for i in 0..count {
        let a = off + 4 * i;
        say!("{a:#06x} = {:#010x}", c.ks.bar0_read(a)?);
    }
    Ok(())
}

// ---------------------------------------------------------------- capture / reset

fn wait_state(ch: &Channel, ok: impl Fn(i32) -> bool, secs: f64, what: &str) -> Result<VideoSignalStatus> {
    let t0 = Instant::now();
    loop {
        let s = ch.signal()?;
        if ok(s.state) {
            return Ok(s);
        }
        if t0.elapsed().as_secs_f64() > secs || stopped() {
            bail!("{what} within {secs:.0}s: {}", describe_signal(&s));
        }
        sleep(Duration::from_millis(50));
    }
}

/// A custom timing written by `capture`: window at (0,0) covering the whole line.
fn is_ours(t: &CustomTiming) -> bool {
    let s = t.timing_settings;
    s.x == 0 && s.y == 0 && s.cx == s.cx_total
}

/// Put the card back to normal: maps at their defaults (EDID first, so two maps never share an
/// address), our custom timings removed, analog clamp on, input re-selected so the driver
/// re-initialises the ADV7842.
fn restore_card(c: &mut Ctx, input: u32) -> Result<()> {
    let io = Map::Io.addr();
    c.ks.i2c_write(io, IO_EDID_ADDR, &[Map::Edid.addr()])?;
    c.ks.i2c_write(io, IO_CP_ADDR, &[Map::Cp.addr()])?;
    let timings = c.ch.custom_timings()?;
    let keep: Vec<CustomTiming> = timings.iter().copied().filter(|t| !is_ours(t)).collect();
    if keep.len() != timings.len() {
        c.ch.set_custom_timings(&keep)?;
    }
    let io30 = c.ks.rd(Map::Io, 0x30)?;
    c.ks.i2c_write(io, 0x30, &[io30 | 0x80])?;
    c.ch.set_input_source(input)?;
    say!("card restored: maps at their defaults, clamp on, input {} re-selected", sdk::input_name(input));
    Ok(())
}

fn maps_moved(ks: &mut KsDevice) -> Result<bool> {
    Ok(ks.rd(Map::Io, IO_CP_ADDR)? != Map::Cp.addr() || ks.rd(Map::Io, IO_EDID_ADDR)? != Map::Edid.addr())
}

fn reset(o: &DeviceOpts) -> Result<()> {
    let mut c = Ctx::open(o)?;
    let input = c.ch.input_source()?;
    restore_card(&mut c, input)
}

fn capture_cmd(o: &DeviceOpts, a: CaptureArgs) -> Result<()> {
    let fmt = match a.format {
        CapFormat::Rgb10 => Format::Rgb10,
        CapFormat::Y16 => Format::Y16,
    };
    let plan = match a.width {
        Some(w) => timing::plan_freerun(w, a.lines, a.rate)?,
        None => timing::plan_auto(a.lines, a.rate)?,
    };
    let frames = a.frames.unwrap_or_else(|| (a.seconds * plan.frame_rate_hz).ceil().max(1.0) as u32);
    let fake = FakeSync::new(plan.lines, plan.fake_hz())?;
    let recipe = Recipe {
        adc: a.adcs()?,
        pll_div: plan.pll_div,
        fr_ll: plan.fr_ll,
        lines: plan.lines,
        clamp: a.clamp == OnOff::On,
        extra: a.extra()?,
    };

    let s = Session::create(&o.out_dir, "capture")?;
    let mut c = Ctx::open(o)?;
    say!("clock: {}", plan.describe());
    if maps_moved(&mut c.ks)? {
        say!("the card was left in capture mode by an interrupted run; resetting first");
        let input = c.ch.input_source()?;
        restore_card(&mut c, input)?;
        sleep(Duration::from_millis(1500));
    }
    let input0 = c.ch.input_source()?;
    let scan0 = c.ch.input_scan()?;
    let r = run(&mut c, &s, &a, fmt, &plan, frames, &fake, &recipe);
    if let Err(e) = &r {
        say!("!! {e:#}");
    }
    let rr = restore_card(&mut c, input0).and_then(|_| c.ch.set_input_scan(scan0));
    r?;
    rr
}

#[allow(clippy::too_many_arguments)]
fn run(c: &mut Ctx, s: &Session, a: &CaptureArgs, fmt: Format, plan: &ClockPlan, frames: u32, fake: &FakeSync, recipe: &Recipe) -> Result<()> {
    let io = Map::Io.addr();
    let (w, h) = (plan.pll_div, plan.lines);

    // 1. Component, selected the normal way: the lib sets the ADV7842 up for it. Input colour =
    //    output colour, full range, so the FPGA colour matrix is identity.
    c.ch.set_input_scan(false)?;
    let color = if fmt == Format::Rgb10 { sdk::COLOR_RGB } else { sdk::COLOR_YUV601 };
    c.ch.set_input_color(color, sdk::QUANT_FULL)?;
    c.ch.set_input_source(sdk::INPUT_COMPONENT)?;
    sleep(Duration::from_millis(1500));

    // 2. The raw recipe on the real CP, while it is still at 0x44.
    s.write_json("recipe.json", recipe)?;
    say!("applying the raw-ADC recipe:");
    bus::apply(&mut c.ks, &recipe.steps())?;

    // 3. Move the CP away, put the EDID RAM on 0x44 and write the fake STDI readbacks there.
    c.ks.i2c_write(io, IO_CP_ADDR, &[CP_NEW])?;
    c.ks.rd_raw(CP_NEW, 0xFF).context("the CP map does not answer at its new address")?;
    c.ks.i2c_write(io, IO_EDID_ADDR, &[Map::Cp.addr()])?;
    let write_fake = |ks: &mut KsDevice| -> Result<()> {
        for (reg, val) in fake.regs()? {
            ks.i2c_write(Map::Cp.addr(), reg, &[val])?;
        }
        Ok(())
    };
    write_fake(&mut c.ks)?;
    let sig = wait_state(&c.ch, |st| st >= 1, 15.0, "the driver did not see the fake signal")?;
    say!("driver sees: {}", describe_signal(&sig));

    // 4. Custom timing covering the whole CP frame; the SDK only accepts it while a signal is
    //    present, so blank the fake signal once and let the driver re-detect it with the new timing.
    let d = fake.decoded()?;
    let ct = CustomTiming {
        sync_info: sdk::SyncInfo {
            sync_type: d.sync_type,
            hs_polarity: d.hs_pol as u8,
            vs_polarity: d.vs_pol as u8,
            interlaced: d.interlaced as u8,
            frame_duration: d.frame_duration,
            vsync_line_count: d.vs_lines as u16,
            frame_line_count: d.frame_lines,
        },
        timing_settings: sdk::TimingSettings { aspect_x: 4, aspect_y: 3, x: 0, y: 0, cx: w, cy: h, cx_total: w, clamp_pos: 0 },
    };
    let mut list: Vec<CustomTiming> = c.ch.custom_timings()?.into_iter().filter(|t| !is_ours(t)).collect();
    list.push(ct);
    c.ch.set_custom_timings(&list)?;
    let _ = c.ch.set_custom_timing(&ct);
    c.ks.i2c_write(Map::Cp.addr(), 0xB1, &[0x00])?;
    wait_state(&c.ch, |st| st == 0, 5.0, "the driver did not drop the fake signal")?;
    write_fake(&mut c.ks)?;
    let sig = wait_state(&c.ch, |st| st >= 2, 15.0, "no lock with the custom timing")?;
    say!("locked: {}", describe_signal(&sig));
    if (sig.x, sig.y, sig.cx, sig.cy) != (0, 0, w as i32, h as i32) {
        bail!("the driver's window is {}x{} at ({},{}), not {w}x{h} at (0,0): capture would not be gapless", { sig.cx }, { sig.cy }, { sig.x }, { sig.y });
    }
    let mut pll = [0u8; 2];
    c.ks.i2c_read(io, 0x16, &mut pll)?;
    let pll_div = (((pll[0] & 0x1F) as u16) << 8) | pll[1] as u16;
    if pll_div != plan.pll_div {
        say!("!! PLL_DIV_RATIO reads {pll_div}, planned {}", plan.pll_div);
    }

    // 5. Capture.
    let rec = if a.audio { Some(super::audio::Recorder::start(c.ch.index, s.dir.clone())?) } else { None };
    let spec = Spec {
        fmt,
        cx: w as usize,
        cy: h as usize,
        frames,
        color,
        quant: sdk::QUANT_FULL,
        sample_rate_hz: Some(plan.sample_rate_hz),
        mode: "capture".into(),
        notes: vec![
            format!("clock {}", plan.describe()),
            format!("clamp {}, ADC0/1/2 = {}/{}/{}", if recipe.clamp { "on" } else { "off" }, a.adc0, a.adc1, a.adc2),
            format!("fake STDI frame rate {:.3} Hz", plan.fake_hz()),
        ],
    };
    let sum = capture::run(&c.ch, &spec, s);
    if let Some(r) = rec {
        match r.stop() {
            Ok(x) => say!(
                "  audio: {} SDK frames at {} Hz ({:.2} s), {} missed, peak L/R {:#x}/{:#x}",
                x.frames,
                x.sample_rate,
                x.frames as f64 * 192.0 / x.sample_rate as f64,
                x.missed,
                x.peak[0],
                x.peak[1]
            ),
            Err(e) => say!("  audio failed: {e:#}"),
        }
    }
    sum?;
    say!("session: {}  (mwadc export {} -> per-channel .s16 for vhs-decode)", s.dir.display(), s.dir.display());
    Ok(())
}
