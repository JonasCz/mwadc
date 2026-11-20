//! Hardware commands. Each experiment runs in its own session directory with a log, register
//! snapshots, the write journal (for `mwadc restore`) and the captured frames.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::thread::sleep;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::capture::{self, Spec};
use super::ks::KsDevice;
use super::registry;
use super::sdk::{self, api, Channel, Instance, VideoSignalStatus};
use crate::adv7842::{self, Clock, Map, Step};
use crate::analyze;
use crate::bus::{self, Journal, RegBus};
use crate::cli::*;
use crate::fourcc::Format;
use crate::session::{hexdump, Session};
use crate::timing;
use crate::{say, stopped};

mod alias;

pub fn dispatch(o: &DeviceOpts, cmd: Cmd) -> Result<()> {
    match cmd {
        Cmd::List => list(o),
        Cmd::Probe { no_dumps } => probe(o, no_dumps),
        Cmd::Status { watch } => status(o, watch),
        Cmd::Input { source, scan } => input(o, &source, scan),
        Cmd::I2c { op } => i2c(o, op),
        Cmd::I2cScan { range } => alias::scan(o, &range),
        Cmd::MapAlias { op } => match op {
            AliasOp::Test(a) => alias::test(o, a),
            AliasOp::Lock(a) => alias::lock(o, a),
            AliasOp::Reset { clear_timings } => alias::reset(o, clear_timings),
        },
        Cmd::Bar0 { op } => bar0(o, op),
        Cmd::Raw(a) => raw(o, a),
        Cmd::HdmiDonor(a) => hdmi_donor(o, a),
        Cmd::PrimeHold(a) => prime_hold(o, a),
        Cmd::DonorFree(a) => donor_free(o, a),
        Cmd::Capture(a) => capture_cmd(o, a),
        Cmd::Restore { journal, reselect } => restore(o, &journal, reselect.as_deref()),
        Cmd::Registry { op } => match op {
            RegOp::List { depth } => registry::list(depth),
            RegOp::Set { name, value, key } => registry::set_dword(&key, &name, value),
        },
        Cmd::Plan { .. } | Cmd::Analyze(_) => unreachable!("handled in main"),
    }
}

/// Open SDK channel + our own KS handle. Field order is drop order: the SDK instance goes last.
struct Ctx {
    ch: Channel,
    ks: KsDevice,
    journal: Journal,
    dry_run: bool,
    _inst: Instance,
}

impl Ctx {
    fn open(o: &DeviceOpts) -> Result<Ctx> {
        let inst = Instance::init(o.dll.as_deref())?;
        let ch = Channel::open(select_channel(o)?)?;
        let ks = KsDevice::open(&ch.path, o.i2c_channel, o.unsafe_bar0)?;
        let ci = ch.info()?;
        say!("card: [{}] board {:X} channel {}, serial {}", ch.index, ci.board_index, ci.channel_index, sdk::cstr(&ci.board_serial));
        Ok(Ctx { ch, ks, journal: Journal::default(), dry_run: o.dry_run, _inst: inst })
    }

    fn apply(&mut self, steps: &[Step]) -> Result<()> {
        say!("applying {} register step(s){}:", steps.len(), if self.dry_run { " (dry run)" } else { "" });
        bus::apply(&mut self.ks, &mut self.journal, steps, self.dry_run)
    }

    fn bar0_set(&mut self, off: u32, val: u32) -> Result<()> {
        let before = self.journal.bar0_write(&mut self.ks, off, val, self.dry_run)?;
        say!("  bar0 {off:#06x}: {before:#010x} -> {val:#010x}");
        Ok(())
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
            "  [{i}] board {:X} (rotary switch) channel {}: {} / {} (product {:#x}, rev {}), serial {}, firmware {:#x}, driver {:#x}",
            ci.board_index,
            ci.channel_index,
            sdk::cstr(&ci.family_name),
            sdk::cstr(&ci.product_name),
            { ci.product_id },
            ci.hardware_version as char,
            sdk::cstr(&ci.board_serial),
            { ci.firmware_version },
            { ci.driver_version }
        );
        say!("      path {}", sdk::wide_to_string(&sdk::device_path(i)?));
    }
    Ok(())
}

fn describe_signal(s: &VideoSignalStatus) -> String {
    let pclk = timing::pixel_clock_hz(s.cx_total, s.cy_total, s.frame_duration, s.interlaced != 0);
    format!(
        "{} active {}x{} at ({},{}) total {}x{} {} frame {:.3} Hz, pixel clock {:.3} MHz, colour {} quant {}",
        sdk::state_name(s.state),
        { s.cx },
        { s.cy },
        { s.x },
        { s.y },
        { s.cx_total },
        { s.cy_total },
        if s.interlaced != 0 { "interlaced" } else { "progressive" },
        if s.frame_duration > 0 { 1e7 / s.frame_duration as f64 } else { 0.0 },
        pclk / 1e6,
        { s.color_format },
        { s.quant_range }
    )
}

fn sdk_state(ch: &Channel) -> Result<()> {
    let ci = ch.info()?;
    say!(
        "selected [{}] board {:X} channel {}: {} product {:#x}, serial {}",
        ch.index,
        ci.board_index,
        ci.channel_index,
        sdk::cstr(&ci.product_name),
        { ci.product_id },
        sdk::cstr(&ci.board_serial)
    );
    if ci.product_id != 0x104 {
        say!("  note: this tooling targets the Pro Capture HDMI (product 0x104)");
    }
    let caps = ch.video_caps()?;
    say!(
        "video caps {:#x}, max input {}x{}, max output {}x{}",
        { caps.caps },
        { caps.max_input_width },
        { caps.max_input_height },
        { caps.max_output_width },
        { caps.max_output_height }
    );
    let srcs: Vec<String> = ch.input_sources()?.into_iter().map(sdk::input_name).collect();
    say!("inputs offered: {}", srcs.join(", "));
    say!(
        "current input {}, input scan {}, AV link {}",
        sdk::input_name(ch.input_source()?),
        ch.input_scan()?,
        ch.av_link()?
    );
    say!("signal: {}", describe_signal(&ch.signal()?));
    let sp = ch.input_specific()?;
    if sp.valid != 0 {
        match sp.input_type {
            0x01 => {
                let h = sp.hdmi();
                let t = h.video_timing;
                say!(
                    "HDMI: mode {} hdcp {} {}-bit VIC {} | H active {} total {} (sync {} fp {} bp {}) | V active {} total {} (sync {} fp {} bp {})",
                    h.hdmi_mode,
                    h.hdcp,
                    h.bit_depth,
                    h.vic,
                    { t.h_active },
                    { t.h_total },
                    { t.h_sync_width },
                    { t.h_front_porch },
                    { t.h_back_porch },
                    { t.f0_v_active },
                    { t.f0_v_total },
                    { t.f0_v_sync_width },
                    { t.f0_v_front_porch },
                    { t.f0_v_back_porch }
                );
            }
            0x02 | 0x08 => {
                let c = sp.component();
                let si = c.sync_info;
                say!(
                    "VGA/component sync: type {} interlaced {} frame duration {} vsync lines {} frame lines {}",
                    si.sync_type,
                    si.interlaced,
                    { si.frame_duration },
                    { si.vsync_line_count },
                    { si.frame_line_count }
                );
            }
            t => say!("input specific status for type {t:#x} (not decoded)"),
        }
    }
    let bi = ch.buffer_info()?;
    say!(
        "framestore: {} slots, newest buffering {}, newest buffered {}, buffered full frames {}",
        { bi.max_frames },
        bi.newest_buffering,
        bi.newest_buffered,
        { bi.buffered_full_frames }
    );
    if let Ok(n) = ch.custom_timing_count() {
        say!("custom timings stored: {n}");
    }
    if let Ok(t) = ch.temperature() {
        say!("core temperature: {:.1} C", t as f64 / 10.0);
    }
    Ok(())
}

/// Find the I2C channel on which IO 0xF1..0xFE hold the expected map addresses (doc 09 Q3).
fn i2c_sanity(ks: &mut KsDevice) -> Result<()> {
    let first = ks.i2c_channel;
    for c in std::iter::once(first).chain((0..4).filter(|&c| c != first)) {
        ks.i2c_channel = c;
        let mut b = [0u8; 14];
        if let Err(e) = ks.i2c_read(Map::Io.addr(), 0xF1, &mut b) {
            say!("I2C channel {c}: read of IO 0xF1.. failed: {e:#}");
            continue;
        }
        let mut ok = 0;
        let mut rows = Vec::new();
        for m in Map::ALL {
            if let Some(r) = m.io_addr_reg() {
                let got = b[(r - 0xF1) as usize];
                ok += (got == m.addr()) as u32;
                rows.push(format!("{}={:#04x}{}", m.name(), got, if got == m.addr() { "" } else { "(!)" }));
            }
        }
        say!("I2C channel {c}: IO map addresses {} [{ok}/11 match ADI defaults]", rows.join(" "));
        if ok >= 8 {
            if c != first {
                say!("  -> use --i2c-channel {c}");
            }
            return Ok(());
        }
    }
    ks.i2c_channel = first;
    say!("!! no I2C channel showed the ADV7842 map table; register commands will not work as expected");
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

const DUMP_MAPS: [Map; 7] = [Map::Io, Map::Cp, Map::Afe, Map::Hdmi, Map::Sdp, Map::SdpIo, Map::Infoframe];

fn dump_maps(ks: &mut KsDevice, s: &Session, sub: &str, maps: &[Map]) {
    for &m in maps {
        match read_map(ks, m.addr()) {
            Ok(v) => {
                let _ = s.write_bytes(&format!("{sub}adv7842_{}.bin", m.name()), &v);
                let _ = s.write_bytes(&format!("{sub}adv7842_{}.txt", m.name()), hexdump(0, &v).as_bytes());
            }
            Err(e) => say!("  dump of {} failed: {e:#}", m.name()),
        }
    }
    say!("  ADV7842 map dumps written to {}", s.path(sub).display());
}

const CAPTURE_BLOCK: std::ops::RangeInclusive<u32> = 0x2020..=0x2078;

fn decode_window(v: u32) -> String {
    let (lo, hi) = (v & 0xFFFF, v >> 16);
    format!("start {lo} end {hi} (span {})", hi as i64 - lo as i64 + 1)
}

fn bar0_survey(ks: &mut KsDevice) {
    say!("BAR0 (hidden property 0x40000006):");
    let named: &[(u32, &str)] = &[
        (0x08, "product id (0x104 = Pro Capture HDMI)"),
        (0x18, "PCIe link status"),
        (0x28, "on-board memory size"),
        (0x3C, "reference clock frequency"),
        (0x200, "sync meter control"),
        (0x204, "sync meter status (bit0 valid)"),
        (0x208, "sync meter frame duration (ref clocks)"),
        (0x20C, "sync meter line counts"),
        (0x2020, "capture ch0 control (bit0 enable)"),
        (0x2024, "capture H window"),
        (0x2028, "capture V window field 0"),
        (0x202C, "capture V window field 1"),
        (0x205C, "full-frame pitch"),
        (0x2060, "full-frame height"),
        (0x2064, "quarter pitch"),
        (0x2068, "quarter height"),
    ];
    for &(off, what) in named {
        match ks.bar0_read(off) {
            Ok(v) => {
                let extra = if (0x2024..=0x202C).contains(&off) { format!("  [{}]", decode_window(v)) } else { String::new() };
                say!("  {off:#06x} = {v:#010x}  {what}{extra}");
            }
            Err(e) => {
                say!("  {off:#06x} = ?  ({e:#})");
                if off == 0x08 {
                    say!("  BAR0 property unavailable, skipping the rest");
                    return;
                }
            }
        }
    }
    let mut row = String::new();
    for off in (0x20A0..=0x20F4).step_by(4) {
        if let Ok(v) = ks.bar0_read(off) {
            row.push_str(&format!(" {off:#06x}={v:#x}"));
        }
    }
    say!("  read pipeline 0:{row}");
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
        dump_maps(&mut c.ks, &s, "", &DUMP_MAPS);
    }
    say!("");
    bar0_survey(&mut c.ks);
    say!("");
    if let Err(e) = registry::list(4) {
        say!("registry: {e:#}");
    }
    say!("\nprobe done; report in {}", s.path("log.txt").display());
    Ok(())
}

fn lock_line(c: &mut Ctx) -> String {
    let st = c.ch.signal().map(|s| sdk::state_name(s.state)).unwrap_or("?");
    let r = |ks: &mut KsDevice, m: Map, reg: u8| ks.rd(m, reg).map(|v| format!("{v:02x}")).unwrap_or_else(|_| "??".into());
    let b1 = r(&mut c.ks, Map::Cp, 0xB1);
    let fcl = r(&mut c.ks, Map::Cp, 0xB8) + &r(&mut c.ks, Map::Cp, 0xB9);
    let tmds = r(&mut c.ks, Map::Io, 0x6A);
    let ff = r(&mut c.ks, Map::Cp, 0xFF);
    let ctrl = c.ks.bar0_read(0x2020).map(|v| format!("{v:#x}")).unwrap_or_else(|_| "?".into());
    let meter = c.ks.bar0_read(0x204).map(|v| format!("{v:#x}")).unwrap_or_else(|_| "?".into());
    format!("state {st} | CP B1 {b1} (DVALID=bit7) FCL {fcl} | IO 6A {tmds} | CP FF {ff} (free-run=bit4) | ctrl {ctrl} | meter {meter}")
}

fn status(o: &DeviceOpts, watch: f64) -> Result<()> {
    let mut c = Ctx::open(o)?;
    sdk_state(&c.ch)?;
    loop {
        say!("{}", lock_line(&mut c));
        if watch <= 0.0 || stopped() {
            return Ok(());
        }
        sleep(Duration::from_secs_f64(watch));
    }
}

fn input(o: &DeviceOpts, source: &str, scan: Option<OnOff>) -> Result<()> {
    let c = Ctx::open(o)?;
    if let Some(s) = scan {
        c.ch.set_input_scan(matches!(s, OnOff::On))?;
    }
    let src = sdk::parse_input(source)?;
    c.ch.set_input_source(src)?;
    sleep(Duration::from_millis(1500));
    say!("input {} | scan {} | {}", sdk::input_name(c.ch.input_source()?), c.ch.input_scan()?, describe_signal(&c.ch.signal()?));
    Ok(())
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
            let before = c.journal.i2c_write(&mut c.ks, dev, reg, &vals, o.dry_run)?;
            say!("{} {reg:#04x}: {before:02x?} -> {vals:02x?}", adv7842::dev_name(dev));
        }
        I2cOp::Bench { count } => {
            let v = c.ks.rd(Map::Io, 0x30)?;
            let stats = |name: &str, mut t: Vec<f64>| {
                t.sort_by(|a, b| a.partial_cmp(b).unwrap());
                let p = |q: f64| t[((t.len() - 1) as f64 * q) as usize];
                say!("{name}: n {} min {:.1} median {:.1} p90 {:.1} p99 {:.1} max {:.1} us", t.len(), p(0.0), p(0.5), p(0.9), p(0.99), p(1.0));
            };
            let mut w = Vec::with_capacity(count);
            let mut d = Vec::with_capacity(count);
            let mut lag = Vec::with_capacity(count);
            for _ in 0..count {
                let t0 = std::time::Instant::now();
                let dt0 = c.ch.device_time()?;
                d.push(t0.elapsed().as_secs_f64() * 1e6);
                let t1 = std::time::Instant::now();
                c.ks.i2c_write(Map::Io.addr(), 0x30, &[v])?;
                w.push(t1.elapsed().as_secs_f64() * 1e6);
                let dt1 = c.ch.device_time()?;
                lag.push((dt1 - dt0) as f64 / 10.0);
            }
            stats("I2C write IO 0x30 (one DeviceIoControl)", w);
            stats("device-time read", d);
            stats("device time from before the write to after it", lag);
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
            dump_maps(&mut c.ks, &s, "", &maps);
        }
    }
    Ok(())
}

/// Capture-block registers plus the geometry the driver had when they were recorded.
#[derive(Serialize, Deserialize)]
struct Bar0Record {
    note: String,
    input_source: u32,
    signal_state: i32,
    cx: i32,
    cy: i32,
    cx_total: i32,
    cy_total: i32,
    regs: BTreeMap<String, String>,
}

impl Bar0Record {
    fn capture(c: &mut Ctx, note: &str) -> Result<Bar0Record> {
        let s = c.ch.signal()?;
        let mut regs = BTreeMap::new();
        for off in CAPTURE_BLOCK.step_by(4) {
            regs.insert(format!("{off:#06x}"), format!("{:#010x}", c.ks.bar0_read(off)?));
        }
        Ok(Bar0Record {
            note: note.into(),
            input_source: c.ch.input_source()?,
            signal_state: s.state,
            cx: s.cx,
            cy: s.cy,
            cx_total: s.cx_total,
            cy_total: s.cy_total,
            regs,
        })
    }

    fn values(&self) -> Result<Vec<(u32, u32)>> {
        self.regs
            .iter()
            .map(|(k, v)| Ok((parse_u32(k)?, parse_u32(v)?)))
            .collect::<Result<Vec<_>>>()
    }

    fn load(p: &Path) -> Result<Bar0Record> {
        serde_json::from_slice(&std::fs::read(p).with_context(|| format!("reading {}", p.display()))?)
            .with_context(|| format!("parsing {}", p.display()))
    }
}

/// Write recorded capture-block registers: everything but the control word, then the control word.
fn write_capture_block(c: &mut Ctx, regs: &[(u32, u32)], ctrl_override: Option<u32>) -> Result<()> {
    for &(off, v) in regs.iter().filter(|r| r.0 != 0x2020) {
        if c.ks.bar0_read(off)? != v {
            c.bar0_set(off, v)?;
        }
    }
    let ctrl = ctrl_override.or_else(|| regs.iter().find(|r| r.0 == 0x2020).map(|r| r.1)).unwrap_or(0);
    c.bar0_set(0x2020, ctrl)
}

/// Move the H and V windows to start at 0, keeping their size (doc 11 §16.2).
fn window_zero(c: &mut Ctx) -> Result<()> {
    for off in [0x2024u32, 0x2028, 0x202C] {
        let v = c.ks.bar0_read(off)?;
        let (start, end) = (v & 0xFFFF, v >> 16);
        if v == 0 || start == 0 {
            continue;
        }
        if end < start {
            say!("  window {off:#06x} = {v:#010x} does not look like start/end, left alone");
            continue;
        }
        c.bar0_set(off, (end - start) << 16)?;
    }
    Ok(())
}

/// Window of exactly width x height starting at 0 (the `(n-1)<<16 | 0` form of doc 11 §16.2).
fn window_exact(c: &mut Ctx, width: u32, height: u32) -> Result<()> {
    c.bar0_set(0x2024, (width - 1) << 16)?;
    c.bar0_set(0x2028, (height - 1) << 16)
}

fn bar0(o: &DeviceOpts, op: Bar0Op) -> Result<()> {
    let mut c = Ctx::open(o)?;
    match op {
        Bar0Op::Read { off, count } => {
            for i in 0..count {
                let a = off + 4 * i;
                say!("{a:#06x} = {:#010x}", c.ks.bar0_read(a)?);
            }
        }
        Bar0Op::Write { off, val } => c.bar0_set(off, val)?,
        Bar0Op::Save { file } => {
            let rec = Bar0Record::capture(&mut c, "mwadc bar0 save")?;
            std::fs::write(&file, serde_json::to_string_pretty(&rec)?)?;
            say!("saved capture block ({}x{}, state {}) to {}", rec.cx, rec.cy, sdk::state_name(rec.signal_state), file.display());
        }
        Bar0Op::Load { file, window_zero: wz } => {
            let s = Session::create(&o.out_dir, "bar0-load")?;
            let rec = Bar0Record::load(&file)?;
            write_capture_block(&mut c, &rec.values()?, None)?;
            if wz {
                window_zero(&mut c)?;
            }
            s.write_json("journal.json", &c.journal)?;
        }
    }
    Ok(())
}

fn raw(o: &DeviceOpts, a: RawArgs) -> Result<()> {
    let s = Session::create(&o.out_dir, "raw")?;
    let mut c = Ctx::open(o)?;
    let (clock, _) = parse_clock_spec(&a.clock)?;
    let cfg = a.raw.config(clock)?;
    s.write_json("recipe.json", &cfg)?;
    c.ch.set_input_scan(false)?;
    c.apply(&cfg.steps())?;
    s.write_json("journal.json", &c.journal)?;
    sleep(Duration::from_millis(500));
    say!("{}", lock_line(&mut c));
    report_changes(&mut c, &mut HashSet::new())?;
    say!("undo with: mwadc restore {}", s.path("journal.json").display());
    Ok(())
}

fn restore(o: &DeviceOpts, journal: &Path, reselect: Option<&str>) -> Result<()> {
    let mut c = Ctx::open(o)?;
    let mut j: Journal = serde_json::from_slice(&std::fs::read(journal)?)?;
    let n = j.restore(&mut c.ks)?;
    say!("restored {n} register write(s) from {}", journal.display());
    if let Some(src) = reselect {
        c.ch.set_input_source(sdk::parse_input(src)?)?;
        say!("re-selected input {src}");
    }
    Ok(())
}

// ---------------------------------------------------------------- experiments

/// Watches the registers we wrote while observing/capturing.
struct Watch {
    reapply: Option<Vec<Step>>,
    hold_ctrl: Option<u32>,
    ctrl_rewrites: u32,
    reported: HashSet<String>,
    /// (interval, hold): periodic voltage-clamp pulse to re-centre a floating input (docs/12 §4.4).
    recenter: Option<(Duration, Duration)>,
    last_recenter: Instant,
    recenters: u32,
}

impl Watch {
    fn new(reapply: Option<Vec<Step>>, hold_ctrl: Option<u32>) -> Watch {
        Watch {
            reapply,
            hold_ctrl,
            ctrl_rewrites: 0,
            reported: HashSet::new(),
            recenter: None,
            last_recenter: Instant::now(),
            recenters: 0,
        }
    }

    fn with_recenter(mut self, r: Option<(Duration, Duration)>) -> Watch {
        self.recenter = r;
        self
    }

    /// Voltage clamp on for `hold`, then back to the previous IO 0x30 value. Not journaled: the
    /// register ends where it started.
    fn pulse_clamp(&mut self, ks: &mut KsDevice, ch: &Channel, hold: Duration, dry_run: bool) -> Result<()> {
        let io30 = ks.rd(Map::Io, 0x30)?;
        let t = ch.device_time().unwrap_or(0);
        self.recenters += 1;
        say!("  recenter #{}: voltage clamp on for {:.1} ms at device time {t} (100 ns units)", self.recenters, hold.as_secs_f64() * 1e3);
        if dry_run {
            return Ok(());
        }
        ks.i2c_write(Map::Io.addr(), 0x30, &[io30 | 0x80])?;
        sleep(hold);
        ks.i2c_write(Map::Io.addr(), 0x30, &[io30])
    }

    fn tick(&mut self, ks: &mut KsDevice, journal: &mut Journal, dry_run: bool, ch: &Channel) -> Result<()> {
        if let Some((every, hold)) = self.recenter {
            if self.last_recenter.elapsed() >= every {
                self.last_recenter = Instant::now();
                self.pulse_clamp(ks, ch, hold, dry_run)?;
            }
        }
        if let Some(ctrl) = self.hold_ctrl {
            if ks.bar0_read(0x2020)? == 0 {
                journal.bar0_write(ks, 0x2020, ctrl, dry_run)?;
                self.ctrl_rewrites += 1;
                if self.ctrl_rewrites <= 5 || self.ctrl_rewrites % 50 == 0 {
                    say!("  control word was 0, rewrote {ctrl:#x} (#{})", self.ctrl_rewrites);
                }
            }
        }
        let changed = journal.verify(ks)?;
        if changed.is_empty() {
            return Ok(());
        }
        for (e, now) in &changed {
            let k = format!("{e:?}->{now:#x}");
            if self.reported.insert(k) {
                say!("  driver overwrote {e:?}: now {now:#x}");
            }
        }
        if let Some(steps) = &self.reapply {
            let only_bar0 = changed.iter().all(|(e, _)| matches!(e, bus::Entry::Bar0 { .. }));
            if !only_bar0 {
                bus::apply(ks, journal, steps, dry_run)?;
            }
        }
        Ok(())
    }
}

fn report_changes(c: &mut Ctx, seen: &mut HashSet<String>) -> Result<usize> {
    let ch = c.journal.verify(&mut c.ks)?;
    for (e, now) in &ch {
        if seen.insert(format!("{e:?}->{now:#x}")) {
            say!("  driver overwrote {e:?}: now {now:#x}");
        }
    }
    Ok(ch.len())
}

fn observe(c: &mut Ctx, secs: f64, watch: &mut Watch) -> Result<()> {
    say!("observing lock state and register persistence for {secs:.1}s:");
    let t0 = Instant::now();
    let mut last = String::new();
    while t0.elapsed().as_secs_f64() < secs && !stopped() {
        let l = lock_line(c);
        if l != last {
            say!("  [{:5.2}s] {l}", t0.elapsed().as_secs_f64());
            last = l;
        }
        watch.tick(&mut c.ks, &mut c.journal, c.dry_run, &c.ch)?;
        sleep(Duration::from_millis(200));
    }
    Ok(())
}

fn wait_state(ch: &Channel, min_state: i32, secs: f64) -> Result<VideoSignalStatus> {
    let t0 = Instant::now();
    loop {
        let s = ch.signal()?;
        if s.state >= min_state {
            return Ok(s);
        }
        if t0.elapsed().as_secs_f64() > secs || stopped() {
            bail!("no lock within {secs:.0}s: {}", describe_signal(&s));
        }
        sleep(Duration::from_millis(100));
    }
}

fn snapshot(c: &mut Ctx, s: &Session, tag: &str) -> Result<()> {
    say!("snapshot '{tag}':");
    dump_maps(&mut c.ks, s, &format!("{tag}/"), &[Map::Io, Map::Cp, Map::Afe, Map::Hdmi]);
    match Bar0Record::capture(c, tag) {
        Ok(r) => s.write_json(&format!("{tag}/bar0.json"), &r)?,
        Err(e) => say!("  BAR0 snapshot failed: {e:#}"),
    }
    Ok(())
}

struct Colour {
    color: i32,
    quant: i32,
}

fn colour(cap: &CaptureOpts, fmt: Format) -> Result<Colour> {
    let color = match cap.color.as_str() {
        "auto" => {
            if fmt.is_rgb() {
                sdk::COLOR_RGB
            } else {
                sdk::COLOR_YUV601
            }
        }
        "rgb" => sdk::COLOR_RGB,
        "yuv601" => sdk::COLOR_YUV601,
        "yuv709" => sdk::COLOR_YUV709,
        "keep" | "unknown" => sdk::COLOR_UNKNOWN,
        x => bail!("--color takes auto, rgb, yuv601, yuv709, keep; got {x}"),
    };
    let quant = match cap.quant.as_str() {
        "full" => sdk::QUANT_FULL,
        "limited" => sdk::QUANT_LIMITED,
        "keep" | "unknown" => sdk::QUANT_UNKNOWN,
        x => bail!("--quant takes full, limited, keep; got {x}"),
    };
    Ok(Colour { color, quant })
}

/// Make the SDK's input colour format equal to the output format so the FPGA colour matrix is
/// identity (doc 11 §6). Done before the ADV7842 recipe, because the driver may re-program
/// the receiver when this changes.
fn set_colour(c: &Ctx, col: &Colour) -> Result<()> {
    if col.color != sdk::COLOR_UNKNOWN {
        c.ch.set_input_color(col.color, col.quant)?;
        say!("SDK input colour format {} / quantization {} (output uses the same)", col.color, col.quant);
    }
    Ok(())
}

fn run_capture(
    c: &mut Ctx,
    s: &Session,
    cap: &CaptureOpts,
    (cx, cy): (usize, usize),
    rate: Option<f64>,
    mode: &str,
    notes: Vec<String>,
    watch: &mut Watch,
) -> Result<capture::Summary> {
    let fmt = Format::parse(&cap.format)?;
    let col = colour(cap, fmt)?;
    let (cx, cy) = match &cap.size {
        Some(sz) => parse_size(sz)?,
        None => (cx, cy),
    };
    let spec = Spec {
        fmt,
        cx,
        cy,
        frames: cap.frames,
        color: col.color,
        quant: col.quant,
        sequential: !cap.newest_only,
        stall: Duration::from_secs_f64(cap.stall),
        sample_rate_hz: rate,
        mode: mode.into(),
        notes,
    };
    let rec = if cap.audio { Some(super::audio::Recorder::start(c.ch.index, s.dir.clone())?) } else { None };
    let Ctx { ch, ks, journal, dry_run, .. } = c;
    let dry = *dry_run;
    let sum = capture::run(ch, &spec, s, &mut |ch| watch.tick(ks, journal, dry, ch));
    if let Some(r) = rec {
        match r.stop() {
            Ok(a) => say!(
                "  audio: {} SDK frames at {} Hz ({:.2} s), {} missed, peak L/R {:#x}/{:#x} (32-bit, MSB-aligned)",
                a.frames,
                a.sample_rate,
                a.frames as f64 * 192.0 / a.sample_rate as f64,
                a.missed,
                a.peak[0],
                a.peak[1]
            ),
            Err(e) => say!("  audio failed: {e:#}"),
        }
    }
    let sum = sum?;
    if watch.ctrl_rewrites > 0 {
        say!("  control word rewritten {} time(s) during capture", watch.ctrl_rewrites);
    }
    if !cap.no_analyze && sum.captured > 0 {
        say!("");
        let o = analyze::Opts { field: None, tone_hz: cap.tone, rate_hz: None, export: None, line_dc: false, max_frames: 8 };
        if let Err(e) = analyze::run(&s.dir, &o) {
            say!("analysis failed: {e:#}");
        }
    }
    Ok(sum)
}

/// Route D (doc 11 §14.2): lock on HDMI, then move the CP onto the ADCs.
fn hdmi_donor(o: &DeviceOpts, a: HdmiDonorArgs) -> Result<()> {
    let s = Session::create(&o.out_dir, "hdmi-donor")?;
    let mut c = Ctx::open(o)?;
    sdk_state(&c.ch)?;

    c.ch.set_input_scan(false)?;
    if c.ch.input_source()? != sdk::INPUT_HDMI {
        say!("selecting HDMI input");
        c.ch.set_input_source(sdk::INPUT_HDMI)?;
    }
    let fmt = Format::parse(&a.cap.format)?;
    set_colour(&c, &colour(&a.cap, fmt)?)?;

    say!("waiting up to {:.0}s for HDMI lock ...", a.wait_lock);
    let sig = wait_state(&c.ch, 3, a.wait_lock)?;
    say!("donor: {}", describe_signal(&sig));
    if sig.interlaced != 0 {
        say!("!! interlaced donor: prefer a progressive mode (the capture path weaves fields)");
    }
    if sig.cx > 2048 || sig.cy > 2160 {
        say!("!! active area above the card's 2048x2160 limit; pick a smaller HDMI mode");
    }
    let pclk = timing::pixel_clock_hz(sig.cx_total, sig.cy_total, sig.frame_duration, sig.interlaced != 0);
    let line_hz = pclk / sig.cx_total.max(1) as f64;
    snapshot(&mut c, &s, "before")?;

    let (clock, rate, gapless, mode) = match a.clock.clock.as_str() {
        "keep" => (Clock::Keep, Some(pclk), false, "keep"),
        "line-locked" => (Clock::LineLocked { pll_div: sig.cx_total as u16 }, Some(pclk), false, "line-locked"),
        "freerun-match" => {
            let p = timing::plan_match_line(sig.cx_total as u16, sig.cy_total as u16, line_hz)?;
            say!("clock plan: {}", p.describe());
            (Clock::FreeRun { pll_div: p.pll_div, fr_ll: p.fr_ll, lines: p.lines }, Some(p.sample_rate_hz), false, "freerun-match")
        }
        "freerun-gapless" => {
            let p = timing::plan_freerun(sig.cx as u16, sig.cy as u16, a.clock.rate)?;
            say!("clock plan (CP line = capture width {}, frame = {} lines): {}", { sig.cx }, { sig.cy }, p.describe());
            (Clock::FreeRun { pll_div: p.pll_div, fr_ll: p.fr_ll, lines: p.lines }, Some(p.sample_rate_hz), true, "freerun-gapless")
        }
        x => bail!("--clock takes keep, line-locked, freerun-match, freerun-gapless; got {x}"),
    };
    let cfg = a.raw.config(clock)?;
    s.write_json("recipe.json", &cfg)?;
    let steps = cfg.steps();
    c.apply(&steps)?;
    if a.window_zero || gapless {
        say!("moving the FPGA capture window to x=0, y=0:");
        window_zero(&mut c)?;
    }
    s.write_json("journal.json", &c.journal)?;

    let mut watch = Watch::new(a.raw.reapply.then(|| steps.clone()), None).with_recenter(a.raw.recenter()?);
    observe(&mut c, a.observe, &mut watch)?;
    let notes = vec![
        format!("route D, clock {mode}, donor {}", describe_signal(&sig)),
        format!("ADC0/1/2 = {}/{}/{}", a.raw.adc0, a.raw.adc1, a.raw.adc2),
    ];
    let sum = run_capture(&mut c, &s, &a.cap, (sig.cx as usize, sig.cy as usize), rate, mode, notes, &mut watch);
    s.write_json("journal.json", &c.journal)?;
    let _ = snapshot(&mut c, &s, "after");
    if a.restore {
        let n = c.journal.restore(&mut c.ks)?;
        c.ch.set_input_source(sdk::INPUT_HDMI)?;
        say!("restored {n} write(s) and re-selected HDMI");
    } else {
        say!("left configured; undo with: mwadc restore {} --reselect hdmi", s.path("journal.json").display());
    }
    sum.map(|_| ())
}

/// Prime-and-hold (doc 11 §16.3, §17.2): the driver's frame template survives signal loss, so
/// re-enabling the FPGA writer after the donor is gone should keep frames coming.
fn prime_hold(o: &DeviceOpts, a: PrimeHoldArgs) -> Result<()> {
    let s = Session::create(&o.out_dir, "prime-hold")?;
    let mut c = Ctx::open(o)?;
    c.ch.set_input_scan(false)?;
    let fmt = Format::parse(&a.cap.format)?;
    set_colour(&c, &colour(&a.cap, fmt)?)?;
    let sig = wait_state(&c.ch, 2, 5.0).context("prime-hold needs a locked donor first (HDMI or component)")?;
    say!("primed by: {} on {}", describe_signal(&sig), sdk::input_name(c.ch.input_source()?));
    let rec = Bar0Record::capture(&mut c, "prime-hold: capture block while the donor was locked")?;
    s.write_json("prime.json", &rec)?;
    let ctrl = c.ks.bar0_read(0x2020)?;
    say!("control word while primed: {ctrl:#x}; record saved to {} (usable as donor-free --template)", s.path("prime.json").display());
    if ctrl == 0 {
        bail!("the capture control word is 0 while locked: the FPGA writer is not running, nothing to hold");
    }
    snapshot(&mut c, &s, "primed")?;

    let (w, h) = (sig.cx as u16, sig.cy as u16);
    let p = timing::plan_freerun(w, h, a.rate)?;
    say!("clock plan: {}", p.describe());
    let cfg = a.raw.config(Clock::FreeRun { pll_div: p.pll_div, fr_ll: p.fr_ll, lines: p.lines })?;
    s.write_json("recipe.json", &cfg)?;
    let steps = cfg.steps();
    c.apply(&steps)?;
    window_zero(&mut c)?;

    if !a.keep_donor {
        say!(">>> remove the donor now (unplug HDMI / the sync signal). Waiting up to {:.0}s for state NONE ...", a.wait_removal);
        let t0 = Instant::now();
        loop {
            let st = c.ch.signal()?.state;
            if st == 0 {
                break;
            }
            if t0.elapsed().as_secs_f64() > a.wait_removal || stopped() {
                bail!("donor still detected (state {})", sdk::state_name(st));
            }
            sleep(Duration::from_millis(100));
        }
        sleep(Duration::from_millis(500));
        let now = c.ks.bar0_read(0x2020)?;
        say!("donor gone; control word now {now:#x} (driver StopInput writes 0)");
        report_changes(&mut c, &mut HashSet::new())?;
        if a.raw.reapply {
            c.apply(&steps)?;
        }
        c.bar0_set(0x2020, ctrl)?;
        window_zero(&mut c)?;
    }
    s.write_json("journal.json", &c.journal)?;
    let mut watch = Watch::new(a.raw.reapply.then(|| steps.clone()), Some(ctrl)).with_recenter(a.raw.recenter()?);
    let notes = vec![format!("prime-and-hold, free-run {}", p.describe()), format!("primed by {}", describe_signal(&sig))];
    let r = run_capture(&mut c, &s, &a.cap, (w as usize, h as usize), Some(p.sample_rate_hz), "prime-hold", notes, &mut watch);
    s.write_json("journal.json", &c.journal)?;
    say!("undo with: mwadc restore {}", s.path("journal.json").display());
    r.map(|_| ())
}

/// Donor-free (doc 11 §16.4, Q23): no signal at all. The ADV7842 free-runs; the FPGA writer is
/// started from recorded capture-block registers. Geometry = the driver's frame template, which
/// is 720x480 on a never-primed driver.
fn donor_free(o: &DeviceOpts, a: DonorFreeArgs) -> Result<()> {
    let s = Session::create(&o.out_dir, "donor-free")?;
    let mut c = Ctx::open(o)?;
    c.ch.set_input_scan(false)?;
    let fmt = Format::parse(&a.cap.format)?;
    set_colour(&c, &colour(&a.cap, fmt)?)?;
    let sig = c.ch.signal()?;
    say!("current signal: {}", describe_signal(&sig));
    if sig.state >= 2 {
        say!("note: a signal is locked; this is then a register test, not a donor-free run");
    }
    snapshot(&mut c, &s, "before")?;

    let (w, h, regs, ctrl_override) = match (&a.template, a.synthesize) {
        (Some(p), _) => {
            let rec = Bar0Record::load(p)?;
            say!("template {}: recorded {}x{} on {} ({})", p.display(), rec.cx, rec.cy, sdk::input_name(rec.input_source), rec.note);
            if (rec.cx, rec.cy) != (720, 480) {
                say!("!! not 720x480: valid only if this driver session was primed at {}x{} (doc 11 §16.4, §17.2)", rec.cx, rec.cy);
            }
            (rec.cx as usize, rec.cy as usize, rec.values()?, None)
        }
        (None, true) => {
            let (w, h) = match &a.cap.size {
                Some(sz) => parse_size(sz)?,
                None => (720, 480),
            };
            let cur = Bar0Record::capture(&mut c, "current")?.values()?;
            let ctrl = cur.iter().find(|r| r.0 == 0x2020).map(|r| r.1).unwrap_or(0) | 1;
            say!("synthesizing: current capture block, window {w}x{h} at 0,0, control {ctrl:#x} (speculative)");
            (w, h, cur, Some(ctrl))
        }
        (None, false) => bail!(
            "donor-free needs --template <prime.json | bar0 save file> recorded once with a donor at the target geometry \
             (720x480 for a never-primed driver), or --synthesize to try without one; see docs/12"
        ),
    };

    let p = timing::plan_freerun(w as u16, h as u16, a.rate)?;
    say!("clock plan: {}", p.describe());
    let cfg = a.raw.config(Clock::FreeRun { pll_div: p.pll_div, fr_ll: p.fr_ll, lines: p.lines })?;
    s.write_json("recipe.json", &cfg)?;
    let steps = cfg.steps();
    c.apply(&steps)?;
    sleep(Duration::from_millis(200));
    say!("{}", lock_line(&mut c));

    say!("starting the FPGA input writer from the template:");
    write_capture_block(&mut c, &regs, ctrl_override)?;
    if a.synthesize {
        window_exact(&mut c, w as u32, h as u32)?;
    } else {
        window_zero(&mut c)?;
    }
    s.write_json("journal.json", &c.journal)?;
    let ctrl = c.ks.bar0_read(0x2020)?;
    let mut watch =
        Watch::new(a.raw.reapply.then(|| steps.clone()), (ctrl != 0).then_some(ctrl)).with_recenter(a.raw.recenter()?);
    let notes = vec![
        format!("donor-free, free-run {}", p.describe()),
        match &a.template {
            Some(t) => format!("template {}", t.display()),
            None => "synthesized capture block".into(),
        },
    ];
    let r = run_capture(&mut c, &s, &a.cap, (w, h), Some(p.sample_rate_hz), "donor-free", notes, &mut watch);
    s.write_json("journal.json", &c.journal)?;
    let _ = snapshot(&mut c, &s, "after");
    say!("undo with: mwadc restore {}", s.path("journal.json").display());
    r.map(|_| ())
}

fn capture_cmd(o: &DeviceOpts, a: CaptureArgs) -> Result<()> {
    let s = Session::create(&o.out_dir, "capture")?;
    let mut c = Ctx::open(o)?;
    let fmt = Format::parse(&a.cap.format)?;
    set_colour(&c, &colour(&a.cap, fmt)?)?;
    let sig = c.ch.signal()?;
    say!("signal: {}", describe_signal(&sig));
    let size = if sig.state >= 2 { (sig.cx as usize, sig.cy as usize) } else { (720, 480) };
    let mut watch = Watch::new(None, a.hold_ctrl);
    let notes = vec![format!("plain capture, signal {}", describe_signal(&sig))];
    run_capture(&mut c, &s, &a.cap, size, a.rate, "capture", notes, &mut watch).map(|_| ())
}
