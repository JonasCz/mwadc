//! Register access abstraction, with a journal of original values so every experiment can be
//! logged, verified against later driver activity, and undone.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::adv7842::{Map, Op, Step};
use crate::say;

pub trait RegBus {
    fn i2c_read(&mut self, dev8: u8, reg: u8, buf: &mut [u8]) -> Result<()>;
    fn i2c_write(&mut self, dev8: u8, reg: u8, data: &[u8]) -> Result<()>;
    fn bar0_read(&mut self, off: u32) -> Result<u32>;
    fn bar0_write(&mut self, off: u32, val: u32) -> Result<()>;

    fn rd(&mut self, map: Map, reg: u8) -> Result<u8> {
        self.rd_raw(map.addr(), reg)
    }

    /// Read one register at an arbitrary 8-bit address (maps that have been moved).
    fn rd_raw(&mut self, dev8: u8, reg: u8) -> Result<u8> {
        let mut b = [0u8];
        self.i2c_read(dev8, reg, &mut b)?;
        Ok(b[0])
    }
}

/// BAR0 ranges known from the decompiled driver (doc 11 §16.1). Reads elsewhere may hit
/// read-to-clear interrupt/DMA registers; writes outside the capture block can make the
/// FPGA DMA into host memory.
/// Only offsets the driver itself reads are listed; 0x2000..0x201F is left out because it may
/// hold the capture block's interrupt status.
pub const BAR0_SAFE_READ: &[(u32, u32, &str)] = &[
    (0x0008, 0x000C, "product id"),
    (0x0018, 0x001C, "PCIe link status"),
    (0x0028, 0x002C, "on-board memory size"),
    (0x003C, 0x0040, "reference clock frequency"),
    (0x0200, 0x0210, "video sync meter"),
    (0x2020, 0x2200, "video capture ch0 + read pipelines"),
];
pub const BAR0_SAFE_WRITE: &[(u32, u32, &str)] = &[(0x2020, 0x207C, "video capture ch0 input writer")];

pub fn bar0_check(off: u32, write: bool, allow_unsafe: bool) -> Result<()> {
    if off % 4 != 0 {
        bail!("BAR0 offset {off:#x} is not 4-byte aligned");
    }
    if allow_unsafe {
        if off >= 0x1_0000 {
            bail!("BAR0 offset {off:#x} is beyond 64 KiB; refusing even with --unsafe-bar0");
        }
        return Ok(());
    }
    let table = if write { BAR0_SAFE_WRITE } else { BAR0_SAFE_READ };
    if table.iter().any(|&(lo, hi, _)| off >= lo && off < hi) {
        Ok(())
    } else {
        bail!(
            "BAR0 {} at {off:#x} is outside the known-safe ranges {:x?}; pass --unsafe-bar0 to override",
            if write { "write" } else { "read" },
            table.iter().map(|t| (t.0, t.1)).collect::<Vec<_>>()
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Entry {
    I2c { dev8: u8, reg: u8, before: u8, after: u8 },
    Bar0 { off: u32, before: u32, after: u32 },
}

/// Every write made in a session, with the value it replaced. `restore` walks it backwards.
#[derive(Default, Serialize, Deserialize)]
pub struct Journal {
    pub entries: Vec<Entry>,
}

impl Journal {
    pub fn i2c_write(&mut self, bus: &mut dyn RegBus, dev8: u8, reg: u8, data: &[u8], dry_run: bool) -> Result<Vec<u8>> {
        let mut before = vec![0u8; data.len()];
        bus.i2c_read(dev8, reg, &mut before)?;
        if dry_run {
            say!("  [dry-run] i2c {} {:#04x} <- {:02x?} (was {:02x?})", crate::adv7842::dev_name(dev8), reg, data, before);
            return Ok(before);
        }
        bus.i2c_write(dev8, reg, data)?;
        for (i, (&b, &a)) in before.iter().zip(data).enumerate() {
            self.entries.push(Entry::I2c { dev8, reg: reg.wrapping_add(i as u8), before: b, after: a });
        }
        Ok(before)
    }

    pub fn bar0_write(&mut self, bus: &mut dyn RegBus, off: u32, val: u32, dry_run: bool) -> Result<u32> {
        let before = bus.bar0_read(off)?;
        if dry_run {
            say!("  [dry-run] bar0 {off:#06x} <- {val:#010x} (was {before:#010x})");
            return Ok(before);
        }
        bus.bar0_write(off, val)?;
        self.entries.push(Entry::Bar0 { off, before, after: val });
        Ok(before)
    }

    /// Re-read everything written and report what the driver has changed since.
    pub fn verify(&self, bus: &mut dyn RegBus) -> Result<Vec<(Entry, u32)>> {
        let mut changed = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for e in self.entries.iter().rev() {
            match *e {
                Entry::I2c { dev8, reg, after, .. } => {
                    if !seen.insert((0u8, dev8 as u32, reg as u32)) {
                        continue;
                    }
                    let mut b = [0u8];
                    bus.i2c_read(dev8, reg, &mut b)?;
                    if b[0] != after {
                        changed.push((e.clone(), b[0] as u32));
                    }
                }
                Entry::Bar0 { off, after, .. } => {
                    if !seen.insert((1u8, off, 0)) {
                        continue;
                    }
                    let now = bus.bar0_read(off)?;
                    if now != after {
                        changed.push((e.clone(), now));
                    }
                }
            }
        }
        Ok(changed)
    }

    pub fn restore(&mut self, bus: &mut dyn RegBus) -> Result<usize> {
        let n = self.entries.len();
        for e in self.entries.drain(..).rev() {
            match e {
                Entry::I2c { dev8, reg, before, .. } => bus.i2c_write(dev8, reg, &[before])?,
                Entry::Bar0 { off, before, .. } => bus.bar0_write(off, before)?,
            }
        }
        Ok(n)
    }
}

/// Apply a recipe, logging each register's old and new value.
pub fn apply(bus: &mut dyn RegBus, journal: &mut Journal, steps: &[Step], dry_run: bool) -> Result<()> {
    for s in steps {
        match &s.op {
            Op::Write { map, reg, val } => {
                let before = journal.i2c_write(bus, map.addr(), *reg, &[*val], dry_run)?;
                say!("  {:<4} {:#04x}: {:#04x} -> {:#04x}  {}", map.name(), reg, before[0], val, s.why);
            }
            Op::Rmw { map, reg, mask, val } => {
                let cur = bus.rd(*map, *reg)?;
                let new = (cur & !mask) | (val & mask);
                journal.i2c_write(bus, map.addr(), *reg, &[new], dry_run)?;
                say!("  {:<4} {:#04x}: {:#04x} -> {:#04x}  {}", map.name(), reg, cur, new, s.why);
            }
            Op::Seq { map, reg, vals } => {
                let before = journal.i2c_write(bus, map.addr(), *reg, vals, dry_run)?;
                say!("  {:<4} {:#04x}..: {:02x?} -> {:02x?}  {}", map.name(), reg, before, vals, s.why);
            }
        }
    }
    Ok(())
}

/// In-memory bus for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MockBus {
    pub i2c: std::collections::HashMap<(u8, u8), u8>,
    pub bar0: std::collections::HashMap<u32, u32>,
}

#[cfg(test)]
impl RegBus for MockBus {
    fn i2c_read(&mut self, dev8: u8, reg: u8, buf: &mut [u8]) -> Result<()> {
        for (i, b) in buf.iter_mut().enumerate() {
            *b = *self.i2c.get(&(dev8, reg.wrapping_add(i as u8))).unwrap_or(&0);
        }
        Ok(())
    }
    fn i2c_write(&mut self, dev8: u8, reg: u8, data: &[u8]) -> Result<()> {
        for (i, &b) in data.iter().enumerate() {
            self.i2c.insert((dev8, reg.wrapping_add(i as u8)), b);
        }
        Ok(())
    }
    fn bar0_read(&mut self, off: u32) -> Result<u32> {
        Ok(*self.bar0.get(&off).unwrap_or(&0))
    }
    fn bar0_write(&mut self, off: u32, val: u32) -> Result<()> {
        self.bar0.insert(off, val);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::adv7842::*;

    #[test]
    fn apply_verify_restore_roundtrip() {
        let mut bus = MockBus::default();
        bus.i2c.insert((0x44, 0xBF), 0xF4);
        bus.i2c.insert((0x40, 0x05), 0x28);
        let cfg = RawConfig {
            adc: [None; 3],
            to_graphics: false,
            io02: None,
            clear_data_blank: true,
            dpp_bypass: false,
            aa: Aa::Keep,
            clamp: Clamp::Keep,
            gain: Gain::Keep,
            offset: Offset::Keep,
            clock: Clock::FreeRun { pll_div: 720, fr_ll: 515, lines: 480 },
            anvc: None,
            voltage_clamp: None,
            current_clamp: None,
            extra: vec![],
        };
        let mut j = Journal::default();
        apply(&mut bus, &mut j, &cfg.steps(), false).unwrap();
        assert_eq!(bus.i2c[&(0x44, 0xBF)], 0xF1, "RMW keeps the upper bits");
        assert_eq!(bus.i2c[&(0x40, 0x05)], 0x20);
        assert!(j.verify(&mut bus).unwrap().is_empty());
        bus.i2c.insert((0x40, 0x05), 0x28); // the driver "fights back"
        assert_eq!(j.verify(&mut bus).unwrap().len(), 1);
        j.restore(&mut bus).unwrap();
        assert_eq!(bus.i2c[&(0x44, 0xBF)], 0xF4);
        assert_eq!(bus.i2c[&(0x40, 0x16)], 0x00);
    }

    #[test]
    fn bar0_guard() {
        assert!(bar0_check(0x2024, true, false).is_ok());
        assert!(bar0_check(0x0280, true, false).is_err());
        assert!(bar0_check(0x0204, false, false).is_ok());
        assert!(bar0_check(0x2026, false, false).is_err());
        assert!(bar0_check(0x2004, false, false).is_err());
        assert!(bar0_check(0x20B4, true, false).is_err());
    }
}
