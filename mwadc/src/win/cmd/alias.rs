//! Map-alias experiments (docs/11 §19): `i2c-scan` (Q30) and `map-alias test|lock|reset` (Q29).
//!
//! The ADV7842 maps can be moved with IO 0xF1..0xFE. The Magewell lib decides "signal present"
//! for Component from six CP-map readbacks at 0x44. If the CP map is moved away and the EDID map
//! (plain RAM) put on 0x44, those reads return whatever we wrote there. The IO map (0x40) never
//! moves, so this tool can always undo it.

use super::*;
use crate::alias::{self, FakeSync};

/// Registers the lib reads in the CP map, plus 0xC8 which it also writes.
const LIB_REGS: [u8; 7] = [0xB1, 0xB3, 0xB4, 0xB5, 0xB8, 0xB9, 0xC8];

fn io_map_table(ks: &mut KsDevice) -> Result<[u8; 14]> {
    let mut b = [0u8; 14];
    ks.i2c_read(Map::Io.addr(), 0xF1, &mut b).context("reading the IO map address table (IO 0xF1..0xFE)")?;
    Ok(b)
}

fn map_addr_now(table: &[u8; 14], m: Map) -> u8 {
    match m.io_addr_reg() {
        Some(r) => table[(r - 0xF1) as usize],
        None => m.addr(),
    }
}

/// Refuse to start from a state where a map has already been moved.
fn require_default_maps(ks: &mut KsDevice) -> Result<()> {
    let t = io_map_table(ks)?;
    for m in Map::ALL {
        if map_addr_now(&t, m) != m.addr() {
            bail!(
                "the {} map is at {:#04x}, not its default {:#04x}: run `mwadc map-alias reset` (or restore a journal) first",
                m.name(),
                map_addr_now(&t, m),
                m.addr()
            );
        }
    }
    Ok(())
}

/// Read register 0 of an address. Err = the I2C layer reported a failure (NACK or otherwise).
fn probe(ks: &mut KsDevice, dev8: u8) -> Result<u8> {
    let mut b = [0u8];
    ks.i2c_read(dev8, 0, &mut b)?;
    Ok(b[0])
}

fn check_new_addr(ks: &mut KsDevice, addr: u8, force: bool) -> Result<()> {
    if addr & 1 != 0 || addr == 0 {
        bail!("{addr:#04x} is not a usable 8-bit write address (even, non-zero)");
    }
    let t = io_map_table(ks)?;
    if addr == Map::Io.addr() || Map::ALL.into_iter().any(|m| map_addr_now(&t, m) == addr) {
        bail!("{addr:#04x} is already one of the ADV7842 map addresses");
    }
    match probe(ks, addr) {
        Err(e) => {
            say!("{addr:#04x}: no answer ({e:#}) -> usable");
            Ok(())
        }
        Ok(v) if force => {
            say!("!! {addr:#04x} answers (reg 0 = {v:#04x}); continuing because of --force");
            Ok(())
        }
        Ok(v) => bail!(
            "{addr:#04x} answers (reg 0 = {v:#04x}): either another chip lives there or this I2C layer does not report NACKs. \
             Run `mwadc i2c-scan`, pick another --cp-new, or pass --force"
        ),
    }
}

fn save_journal(c: &Ctx, s: &Session) {
    if let Err(e) = s.write_json("journal.json", &c.journal) {
        say!("!! could not write journal.json: {e:#}");
    }
}

fn diff_indices(a: &[u8], b: &[u8]) -> Vec<usize> {
    a.iter().zip(b).enumerate().filter(|(_, (x, y))| x != y).map(|(i, _)| i).collect()
}

fn show_diffs(what: &str, d: &[usize], a: &[u8], b: &[u8]) {
    if d.is_empty() {
        say!("  {what}: identical");
        return;
    }
    let first: Vec<String> = d.iter().take(8).map(|&i| format!("{i:#04x}:{:02x}->{:02x}", a[i], b[i])).collect();
    say!("  {what}: {} of {} bytes differ ({}{})", d.len(), a.len(), first.join(" "), if d.len() > 8 { " ..." } else { "" });
}

// ---------------------------------------------------------------- i2c-scan (Q30)

pub(super) fn scan(o: &DeviceOpts, range: &str) -> Result<()> {
    let (lo, hi) = alias::parse_range(range)?;
    let mut c = Ctx::open(o)?;
    let t = io_map_table(&mut c.ks)?;
    say!("ADV7842 map addresses now (from IO 0xF1..): {}", {
        Map::ALL.into_iter().map(|m| format!("{}={:#04x}", m.name(), map_addr_now(&t, m))).collect::<Vec<_>>().join(" ")
    });
    say!("scanning {lo:#04x}..={hi:#04x}: each probe is START, address+W, sub-address 0, restart, address+R, read.");
    say!("(the sub-address write could be latched by a write-only chip; keep to the default range unless needed)");
    let mut answered = Vec::new();
    let mut silent = Vec::new();
    let mut unknown_vals = Vec::new();
    let mut a = lo as u16;
    while a <= hi as u16 {
        let addr = a as u8;
        let known = Map::ALL.into_iter().find(|&m| map_addr_now(&t, m) == addr).map(|m| m.name());
        match probe(&mut c.ks, addr) {
            Ok(v) => {
                say!("  {addr:#04x}  answers  reg0 = {v:#04x}{}", known.map(|n| format!("  (ADV7842 {n} map)")).unwrap_or_default());
                answered.push(addr);
                if known.is_none() {
                    unknown_vals.push(v);
                }
            }
            Err(e) => {
                say!("  {addr:#04x}  no answer  ({e:#})");
                silent.push(addr);
            }
        }
        a += 2;
    }
    let unknown_answers = answered.iter().filter(|&&x| Map::ALL.into_iter().all(|m| map_addr_now(&t, m) != x)).count();
    say!("answering: {answered:02x?}");
    say!("silent (candidates for --cp-new): {silent:02x?}");
    if silent.is_empty() && unknown_answers > 0 {
        let same = unknown_vals.windows(2).all(|w| w[0] == w[1]);
        say!(
            "!! every address answered{}: this I2C path does not report NACKs, so silence cannot be used to find a free address.",
            if same { " with the same value" } else { "" }
        );
        say!("   Use `map-alias test` instead: it checks that the moved CP map really follows, and that 0x44 no longer shows CP data.");
    }
    Ok(())
}

// ---------------------------------------------------------------- map-alias test (Q29, RAM behaviour)

pub(super) fn test(o: &DeviceOpts, a: AliasTestArgs) -> Result<()> {
    if o.dry_run {
        bail!("--dry-run cannot work here (each step reads back what the previous one wrote); `i2c-scan` is the read-only look");
    }
    let s = Session::create(&o.out_dir, "alias-test")?;
    let mut c = Ctx::open(o)?;
    require_default_maps(&mut c.ks)?;
    check_new_addr(&mut c.ks, a.cp_new, a.force)?;
    let cp_old = Map::Cp.addr();
    let edid_old = Map::Edid.addr();
    let cp_before = read_map(&mut c.ks, cp_old).context("reading the CP map")?;
    let edid_before = read_map(&mut c.ks, edid_old).context("reading the EDID map")?;
    s.write_bytes("cp_before.bin", &cp_before)?;
    s.write_bytes("edid_before.bin", &edid_before)?;
    say!("CP map and EDID map read at their default addresses (saved)");

    let r = run_test(&mut c, &s, &a, &cp_before, &edid_before);
    if let Err(e) = &r {
        say!("!! test stopped: {e:#}");
    }
    say!("putting the maps back (journal replay in reverse):");
    save_journal(&c, &s);
    if let Err(e) = c.journal.restore(&mut c.ks) {
        say!("!! journal restore failed: {e:#}");
    }
    // Belt and braces: the IO map is always reachable, so set the two addresses directly.
    for (m, want) in [(Map::Edid, edid_old), (Map::Cp, cp_old)] {
        if let Err(e) = c.ks.i2c_write(Map::Io.addr(), m.io_addr_reg().unwrap(), &[want]) {
            say!("!! could not reset {}: {e:#}", m.name());
        }
    }
    match io_map_table(&mut c.ks) {
        Ok(t) => {
            let ok = Map::ALL.into_iter().all(|m| map_addr_now(&t, m) == m.addr());
            say!("map addresses {}", if ok { "back at their defaults" } else { "NOT all at their defaults: run `mwadc map-alias reset`" });
        }
        Err(e) => say!("!! cannot read the IO address table: {e:#}"),
    }
    match (read_map(&mut c.ks, cp_old), read_map(&mut c.ks, edid_old)) {
        (Ok(cp), Ok(edid)) => {
            show_diffs("CP map after restore vs before (status registers may differ)", &diff_indices(&cp_before, &cp), &cp_before, &cp);
            show_diffs("EDID map after restore vs before", &diff_indices(&edid_before, &edid), &edid_before, &edid);
        }
        _ => say!("!! cannot read the CP/EDID map after restore"),
    }
    r
}

fn run_test(c: &mut Ctx, s: &Session, a: &AliasTestArgs, cp_before: &[u8], edid_before: &[u8]) -> Result<()> {
    let io = Map::Io.addr();
    let cp_old = Map::Cp.addr();
    let edid_old = Map::Edid.addr();

    say!("step 1: move the CP map to {:#04x} (IO 0xFD)", a.cp_new);
    c.journal.i2c_write(&mut c.ks, io, 0xFD, &[a.cp_new], false)?;
    save_journal(c, s);
    sleep(Duration::from_millis(20));
    let cp_new = read_map(&mut c.ks, a.cp_new).context("the CP map does not answer at its new address")?;
    show_diffs("CP map at the new address vs before", &diff_indices(cp_before, &cp_new), cp_before, &cp_new);
    match probe(&mut c.ks, cp_old) {
        Err(e) => say!("  old address {cp_old:#04x}: no answer ({e:#})"),
        Ok(v) => say!("  old address {cp_old:#04x} still answers (reg 0 = {v:#04x}): NACKs are not reported, or another chip lives there"),
    }

    say!("step 2: move the EDID map onto {cp_old:#04x} (IO 0xFA)");
    c.journal.i2c_write(&mut c.ks, io, 0xFA, &[cp_old], false)?;
    save_journal(c, s);
    sleep(Duration::from_millis(20));
    let edid_at_cp = read_map(&mut c.ks, cp_old)?;
    show_diffs("EDID map at the CP's old address vs EDID map before", &diff_indices(edid_before, &edid_at_cp), edid_before, &edid_at_cp);
    s.write_bytes("edid_at_0x44.bin", &edid_at_cp)?;
    if let Ok(v) = probe(&mut c.ks, edid_old) {
        say!("  EDID's old address {edid_old:#04x} still answers (reg 0 = {v:#04x})");
    }

    say!("step 3: is it plain RAM at the lib's registers? (writes are journaled and undone)");
    let mut bad = 0;
    for reg in LIB_REGS {
        for pat in [0xA5u8, 0x5A] {
            c.journal.i2c_write(&mut c.ks, cp_old, reg, &[pat], false)?;
            let got = c.ks.rd_raw(cp_old, reg)?;
            if got != pat {
                bad += 1;
                say!("  reg {reg:#04x}: wrote {pat:#04x}, read {got:#04x}");
            }
        }
    }
    save_journal(c, s);
    say!("  {} of {} write/readbacks on the lib's registers matched", LIB_REGS.len() * 2 - bad, LIB_REGS.len() * 2);
    let mut full_bad = 0;
    if a.full {
        say!("  full ramp over all 256 bytes:");
        for base in (0..256usize).step_by(16) {
            let data: Vec<u8> = (base..base + 16).map(|i| i as u8).collect();
            c.journal.i2c_write(&mut c.ks, cp_old, base as u8, &data, false)?;
        }
        let back = read_map(&mut c.ks, cp_old)?;
        let want: Vec<u8> = (0..=255u8).collect();
        let d = diff_indices(&want, &back);
        full_bad = d.len();
        show_diffs("ramp readback", &d, &want, &back);
        save_journal(c, s);
    }

    say!("step 4: write the fake STDI readbacks (525 lines, 59.94 Hz) and read them back");
    let fake = FakeSync::new(525, 59.94)?;
    let mut fake_bad = 0;
    for (reg, val) in fake.regs()? {
        c.journal.i2c_write(&mut c.ks, cp_old, reg, &[val], false)?;
        let got = c.ks.rd_raw(cp_old, reg)?;
        if got != val {
            fake_bad += 1;
        }
        say!("  reg {reg:#04x} <- {val:#04x}, read {got:#04x}");
    }
    let g = |c: &mut Ctx, r: u8| c.ks.rd_raw(cp_old, r);
    let d = alias::decode(g(c, 0xB1)?, g(c, 0xB3)?, g(c, 0xB4)?, g(c, 0xB5)?, g(c, 0xB8)?, g(c, 0xB9)?);
    say!("  the lib would read: {d:?}");
    save_journal(c, s);

    let pass = bad == 0 && full_bad == 0 && fake_bad == 0 && d.is_some();
    say!(
        "Q29 RAM test: {}",
        if pass {
            "PASS - the EDID map behaves as plain RAM at the lib's registers"
        } else {
            "FAIL - see the mismatches above"
        }
    );
    Ok(())
}

// ---------------------------------------------------------------- map-alias lock (Q29, the real thing)

/// Registers of the real CP (now at `cp_new`) and the faked ones at 0x44 in one line.
fn alias_line(c: &mut Ctx, cp_new: u8) -> String {
    let st = c.ch.signal().map(|s| sdk::state_name(s.state)).unwrap_or("?");
    let rd = |ks: &mut KsDevice, dev: u8, reg: u8| ks.rd_raw(dev, reg).map(|v| format!("{v:02x}")).unwrap_or_else(|_| "??".into());
    let fake = LIB_REGS[..6].iter().map(|&r| rd(&mut c.ks, Map::Cp.addr(), r)).collect::<Vec<_>>().join(" ");
    let real_ff = rd(&mut c.ks, cp_new, 0xFF);
    let real_b1 = rd(&mut c.ks, cp_new, 0xB1);
    let ctrl = c.ks.bar0_read(0x2020).map(|v| format!("{v:#x}")).unwrap_or_else(|_| "?".into());
    let io42 = rd(&mut c.ks, Map::Io.addr(), 0x42);
    format!("state {st} | fake B1 B3 B4 B5 B8 B9 = {fake} | real CP B1 {real_b1} FF {real_ff} (free-run=bit4) | IO 42 {io42} | ctrl {ctrl}")
}

/// Journal entries made before the alias, re-read through the new CP address.
fn verify_pre_alias(c: &mut Ctx, n_pre: usize, cp_new: u8, seen: &mut HashSet<String>) -> usize {
    let mut changed = 0;
    let mut checked = HashSet::new();
    for e in c.journal.entries[..n_pre].iter().rev() {
        if let bus::Entry::I2c { dev8, reg, after, .. } = *e {
            if !checked.insert((dev8, reg)) {
                continue;
            }
            let dev = if dev8 == Map::Cp.addr() { cp_new } else { dev8 };
            if let Ok(now) = c.ks.rd_raw(dev, reg) {
                if now != after {
                    changed += 1;
                    if seen.insert(format!("{dev8:x}:{reg:x}:{now:x}")) {
                        say!("  driver overwrote {} {reg:#04x}: wrote {after:#04x}, now {now:#04x}", adv7842::dev_name(dev8));
                    }
                }
            }
        }
    }
    changed
}

pub(super) fn lock(o: &DeviceOpts, a: AliasLockArgs) -> Result<()> {
    if o.dry_run {
        bail!("--dry-run cannot work here (the lock is observed on the live driver)");
    }
    let s = Session::create(&o.out_dir, "alias-lock")?;
    let mut c = Ctx::open(o)?;
    require_default_maps(&mut c.ks)?;
    check_new_addr(&mut c.ks, a.cp_new, a.force)?;

    let plan = timing::plan_freerun(a.width, a.lines, a.rate)?;
    say!("clock plan: {}", plan.describe());
    // The lib only uses the fake frame duration for timing matching; the FPGA writer follows the
    // real CP syncs. CH1_FCL has 13 bits (>= 13.7 Hz), so slower real frames need --fake-hz.
    let fake = FakeSync::new(a.lines, a.fake_hz.unwrap_or(plan.frame_rate_hz))?;
    say!("fake STDI readback: {:?}", fake.decoded()?);

    // 1. Component selected the normal way, so the lib runs its own _SetInputType on the real CP.
    c.ch.set_input_scan(false)?;
    let fmt = Format::parse(&a.cap.format)?;
    set_colour(&c, &colour(&a.cap, fmt)?)?;
    if c.ch.input_source()? != sdk::INPUT_COMPONENT {
        say!("selecting Component input");
        c.ch.set_input_source(sdk::INPUT_COMPONENT)?;
        sleep(Duration::from_millis(1500));
    }
    say!("before: {}", describe_signal(&c.ch.signal()?));
    if c.ch.signal()?.state >= 2 {
        say!("note: a real signal is already locked on Component; this then only tests that the alias keeps the lock");
    }

    // 2. Raw recipe + free-run clock on the real CP, while it is still at 0x44.
    let cfg = a.raw.config(Clock::FreeRun { pll_div: plan.pll_div, fr_ll: plan.fr_ll, lines: plan.lines })?;
    s.write_json("recipe.json", &cfg)?;
    c.apply(&cfg.steps())?;
    snapshot(&mut c, &s, "before")?;
    save_journal(&c, &s);
    let n_pre = c.journal.entries.len();

    // 3. Alias.
    let dry = false;
    say!("moving the CP map to {:#04x} (IO 0xFD), the EDID map onto 0x44 (IO 0xFA):", a.cp_new);
    c.journal.i2c_write(&mut c.ks, Map::Io.addr(), 0xFD, &[a.cp_new], dry)?;
    let ff = c.ks.rd_raw(a.cp_new, 0xFF).context("the CP map does not answer at its new address; undo with `mwadc map-alias reset`")?;
    say!("  CP map answers at {:#04x} (CP 0xFF = {ff:#04x})", a.cp_new);
    c.journal.i2c_write(&mut c.ks, Map::Io.addr(), 0xFA, &[Map::Cp.addr()], dry)?;
    for (reg, val) in fake.regs()? {
        c.journal.i2c_write(&mut c.ks, Map::Cp.addr(), reg, &[val], dry)?;
    }
    save_journal(&c, &s);
    say!("  fake readbacks written to 0x44: {}", alias_line(&mut c, a.cp_new));

    // 4. Wait for the driver. A non-table timing is reported UNSUPPORTED until a custom timing matches.
    let t0 = Instant::now();
    let mut sent = false;
    let mut last = String::new();
    let sig = loop {
        let sig = c.ch.signal()?;
        let l = alias_line(&mut c, a.cp_new);
        if l != last {
            say!("  [{:5.2}s] {l}", t0.elapsed().as_secs_f64());
            last = l;
        }
        if sig.state >= 2 {
            break Some(sig);
        }
        if sig.state == 1 && !sent && !a.no_custom_timing {
            let st = c.ch.input_specific()?;
            let valid = st.valid;
            let cs = st.component();
            let si = cs.sync_info;
            say!(
                "driver reports UNSUPPORTED; sync info: valid {valid}, type {}, interlaced {}, {} lines (vsync {}), duration {} (100 ns units)",
                { si.sync_type },
                { si.interlaced },
                { si.frame_line_count },
                { si.vsync_line_count },
                { si.frame_duration }
            );
            if valid != 0 && si.frame_line_count != 0 {
                let ct = sdk::CustomTiming {
                    sync_info: si,
                    timing_settings: sdk::TimingSettings {
                        aspect_x: 4,
                        aspect_y: 3,
                        x: 0,
                        y: 0,
                        cx: a.width,
                        cy: a.lines,
                        cx_total: a.width,
                        clamp_pos: 0,
                    },
                };
                c.ch.set_custom_timing(&ct)?;
                say!("  sent custom timing: x=0 y=0 cx={0} cy={1} cxTotal={0}", a.width, a.lines);
                sent = true;
            }
        }
        if t0.elapsed().as_secs_f64() > a.wait_lock || stopped() {
            break None;
        }
        sleep(Duration::from_millis(100));
    };
    let Some(sig) = sig else {
        say!("Q29 lock: FAIL - no lock within {:.0}s: {}", a.wait_lock, describe_signal(&c.ch.signal()?));
        say!("  If the fake registers read back correctly above but the state stays NONE, the lib reads the CP map from somewhere");
        say!("  else or caches; if UNSUPPORTED, the custom timing did not match (compare the sync info above with the timing).");
        say!("undo: mwadc restore {} --reselect component   (or: mwadc map-alias reset)", s.path("journal.json").display());
        return Ok(());
    };
    say!("Q29 lock: the driver reports {}", describe_signal(&sig));

    // 4b. Optional custom timing matching the fake signal, so the lib's window is the whole CP frame.
    // The SDK refuses custom timings while there is no signal, so it is sent now, and the fake
    // readback is blanked for a moment so the lib re-detects the signal and matches the new timing.
    let mut sig = sig;
    if a.full_frame {
        let d = fake.decoded()?;
        let ct = sdk::CustomTiming {
            sync_info: sdk::SyncInfo {
                sync_type: d.sync_type,
                hs_polarity: d.hs_pol as u8,
                vs_polarity: d.vs_pol as u8,
                interlaced: d.interlaced as u8,
                frame_duration: d.frame_duration,
                vsync_line_count: d.vs_lines as u16,
                frame_line_count: d.frame_lines,
            },
            timing_settings: sdk::TimingSettings {
                aspect_x: 4,
                aspect_y: 3,
                x: 0,
                y: 0,
                cx: a.width,
                cy: a.lines,
                cx_total: a.width,
                clamp_pos: 0,
            },
        };
        let before = c.ch.custom_timings()?;
        s.write_json("custom_timings_before.json", &format!("{before:?}"))?;
        // Replace the stored list with ours (the driver had none here); the old list is saved above.
        c.ch.set_custom_timings(&[ct])?;
        if let Err(e) = c.ch.set_custom_timing(&ct) {
            say!("  MWSetCustomVideoTiming: {e:#} (the list was set anyway)");
        }
        say!(
            "sent custom timing for the fake signal: x=0 y=0 cx={0} cy={1} cxTotal={0} (stored timings now: {2})",
            a.width,
            a.lines,
            c.ch.custom_timing_count().map(|n| n.to_string()).unwrap_or_else(|e| format!("? ({e:#})"))
        );
        c.journal.i2c_write(&mut c.ks, Map::Cp.addr(), 0xB1, &[0x00], false)?;
        let t = Instant::now();
        while c.ch.signal()?.state != 0 && t.elapsed().as_secs_f64() < 5.0 {
            sleep(Duration::from_millis(50));
        }
        for (reg, val) in fake.regs()? {
            c.journal.i2c_write(&mut c.ks, Map::Cp.addr(), reg, &[val], false)?;
        }
        let t = Instant::now();
        loop {
            let s2 = c.ch.signal()?;
            if s2.state >= 2 {
                sig = s2;
                break;
            }
            if t.elapsed().as_secs_f64() > a.wait_lock {
                bail!("no relock after the custom timing: {}", describe_signal(&s2));
            }
            sleep(Duration::from_millis(50));
        }
        say!("relocked with the custom timing: {}", describe_signal(&sig));
    }



    // 5. Does the FPGA writer run, and do our settings on the real CP survive?
    let ctrl = c.ks.bar0_read(0x2020)?;
    say!("capture control word BAR0 0x2020 = {ctrl:#x} ({})", if ctrl != 0 { "FPGA input writer running" } else { "0: writer NOT running" });
    say!(
        "window registers: 0x2024 = {:#010x}, 0x2028 = {:#010x}, 0x202c = {:#010x}",
        c.ks.bar0_read(0x2024)?,
        c.ks.bar0_read(0x2028)?,
        c.ks.bar0_read(0x202C)?
    );
    let mut seen = HashSet::new();
    let t1 = Instant::now();
    while t1.elapsed().as_secs_f64() < a.observe && !stopped() {
        let n = verify_pre_alias(&mut c, n_pre, a.cp_new, &mut seen);
        if n > 0 && seen.len() > 20 {
            break;
        }
        sleep(Duration::from_millis(200));
    }
    say!("{}", alias_line(&mut c, a.cp_new));
    if seen.is_empty() {
        say!("the raw recipe registers all kept their values for {:.1}s", a.observe);
    }
    snapshot(&mut c, &s, "locked")?;
    // `snapshot` reads the CP at 0x44, which is EDID RAM now: also save the real CP.
    let mut real_cp = [0u8; 256];
    match c.ks.i2c_read(a.cp_new, 0, &mut real_cp) {
        Ok(()) => {
            s.write_bytes("locked/adv7842_cp_real.bin", &real_cp)?;
            say!("  (locked/adv7842_cp.* is the EDID RAM at 0x44; the real CP at {:#04x} is in locked/adv7842_cp_real.bin)", a.cp_new);
        }
        Err(e) => say!("  reading the real CP at {:#04x} failed: {e:#}", a.cp_new),
    }
    save_journal(&c, &s);

    // The lib rewrites PLL_DIV (IO 0x16/0x17) from its own cxTotal on StartInput, so the sample
    // rate is PLL_DIV x line rate with the driver's PLL_DIV, not the plan's.
    let mut pll = [0u8; 2];
    c.ks.i2c_read(Map::Io.addr(), 0x16, &mut pll)?;
    let pll_div = (((pll[0] & 0x1F) as u16) << 8) | pll[1] as u16;
    let rate = pll_div as f64 * plan.line_rate_hz;
    if pll_div != plan.pll_div {
        say!(
            "the driver set PLL_DIV_RATIO = {pll_div} (plan {}): sample rate {:.6} MSPS, line {:.3} kHz",
            plan.pll_div,
            rate / 1e6,
            plan.line_rate_hz / 1e3
        );
    }

    // 6. Capture. The journal is emptied meanwhile: the capture loop's register watchdog reads
    // journal entries at their original addresses, which the alias has made misleading.
    if a.cap.frames > 0 {
        if ctrl == 0 {
            say!("!! the writer is not running; capturing anyway to see what the driver returns");
        }
        let (w, h) = if sig.cx > 0 && sig.cy > 0 { (sig.cx as usize, sig.cy as usize) } else { (a.width as usize, a.lines as usize) };
        let notes = vec![
            format!("map-alias lock, CP map at {:#04x}, EDID map at 0x44", a.cp_new),
            format!("clock plan {}", plan.describe()),
            format!("PLL_DIV_RATIO read back after lock = {pll_div} -> {:.6} MSPS", rate / 1e6),
            format!("driver state {}", describe_signal(&sig)),
        ];
        let saved = std::mem::take(&mut c.journal);
        let mut watch = Watch::new(None, None).with_recenter(a.raw.recenter()?);
        let r = run_capture(&mut c, &s, &a.cap, (w, h), Some(rate), "map-alias", notes, &mut watch);
        c.journal = saved;
        if let Err(e) = r {
            say!("!! capture failed: {e:#}");
        }
    }
    save_journal(&c, &s);
    say!("the alias is still in place (the driver keeps seeing a locked signal).");
    say!("undo: mwadc restore {} --reselect component   (or just: mwadc map-alias reset)", s.path("journal.json").display());
    Ok(())
}

// ---------------------------------------------------------------- map-alias reset

pub(super) fn reset(o: &DeviceOpts, clear_timings: bool) -> Result<()> {
    let mut c = Ctx::open(o)?;
    let n = c.ch.custom_timing_count()?;
    if clear_timings && !o.dry_run {
        c.ch.set_custom_timings(&[])?;
        say!("custom timings: {n} stored -> {}", c.ch.custom_timing_count()?);
    } else if n > 0 {
        say!("note: the driver has {n} stored custom timing(s); `--clear-timings` removes them");
    }
    let t = io_map_table(&mut c.ks)?;
    say!("before: cp {:#04x}, edid {:#04x}", map_addr_now(&t, Map::Cp), map_addr_now(&t, Map::Edid));
    // EDID first, so the two maps are never on one address.
    if !o.dry_run {
        c.ks.i2c_write(Map::Io.addr(), 0xFA, &[Map::Edid.addr()])?;
        c.ks.i2c_write(Map::Io.addr(), 0xFD, &[Map::Cp.addr()])?;
    }
    let t = io_map_table(&mut c.ks)?;
    say!("after:  cp {:#04x}, edid {:#04x}", map_addr_now(&t, Map::Cp), map_addr_now(&t, Map::Edid));
    let ok = Map::ALL.into_iter().all(|m| map_addr_now(&t, m) == m.addr());
    say!("{}", if ok { "all maps at their default addresses" } else { "!! some maps are still not at their defaults (listed in the IO table above)" });
    Ok(())
}
