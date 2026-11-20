//! ADV7842 register maps and the recipe that turns the CP into a free-running raw three-channel
//! digitizer (docs 03, 11). Register positions are from UG-214/UG-206; values marked "measured" were
//! established on the card (docs 11, 13).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// ADV7842 I2C maps, at the 8-bit addresses the Magewell lib programs (ADI defaults).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Map {
    Io,
    Cp,
    Afe,
    Sdp,
    SdpIo,
    Avlink,
    Cec,
    Infoframe,
    Repeater,
    Edid,
    Hdmi,
    Vdp,
}

impl Map {
    pub const ALL: [Map; 12] = [
        Map::Io,
        Map::Cp,
        Map::Afe,
        Map::Sdp,
        Map::SdpIo,
        Map::Avlink,
        Map::Cec,
        Map::Infoframe,
        Map::Repeater,
        Map::Edid,
        Map::Hdmi,
        Map::Vdp,
    ];

    /// 8-bit (write) address, as used by the Magewell I2C ioctl / KS property.
    pub fn addr(self) -> u8 {
        match self {
            Map::Io => 0x40,
            Map::Cp => 0x44,
            Map::Afe => 0x4C,
            Map::Sdp => 0x90,
            Map::SdpIo => 0x94,
            Map::Avlink => 0x84,
            Map::Cec => 0x80,
            Map::Infoframe => 0x7C,
            Map::Repeater => 0x64,
            Map::Edid => 0x6C,
            Map::Hdmi => 0x68,
            Map::Vdp => 0x48,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Map::Io => "io",
            Map::Cp => "cp",
            Map::Afe => "afe",
            Map::Sdp => "sdp",
            Map::SdpIo => "sdpio",
            Map::Avlink => "avlink",
            Map::Cec => "cec",
            Map::Infoframe => "infoframe",
            Map::Repeater => "repeater",
            Map::Edid => "edid",
            Map::Hdmi => "hdmi",
            Map::Vdp => "vdp",
        }
    }

    /// IO-map register holding this map's programmed address (doc 07 §2).
    pub fn io_addr_reg(self) -> Option<u8> {
        match self {
            Map::Io => None,
            Map::Sdp => Some(0xF1),
            Map::SdpIo => Some(0xF2),
            Map::Avlink => Some(0xF3),
            Map::Cec => Some(0xF4),
            Map::Infoframe => Some(0xF5),
            Map::Afe => Some(0xF8),
            Map::Repeater => Some(0xF9),
            Map::Edid => Some(0xFA),
            Map::Hdmi => Some(0xFB),
            Map::Cp => Some(0xFD),
            Map::Vdp => Some(0xFE),
        }
    }

    pub fn from_addr(dev8: u8) -> Option<Map> {
        Map::ALL.into_iter().find(|m| m.addr() == dev8)
    }
}

/// A map name (`cp`) or a raw 8-bit device address (`0x44`).
pub fn parse_dev(s: &str) -> Result<u8> {
    let l = s.to_ascii_lowercase();
    if let Some(m) = Map::ALL.into_iter().find(|m| m.name() == l) {
        return Ok(m.addr());
    }
    crate::cli::parse_u8(s).with_context(|| format!("unknown I2C map/address '{s}'"))
}

pub fn dev_name(dev8: u8) -> String {
    match Map::from_addr(dev8) {
        Some(m) => m.name().to_string(),
        None => format!("{dev8:#04x}"),
    }
}

/// Pins each ADC's input switch can reach (UG-214 Table 6; the switch code is the Ain number).
/// Confirmed on the card for Ain4 (all three) and Ain6 (ADC2 only).
pub const REACH: [&[u8]; 3] = [&[1, 4, 7, 9, 10, 11], &[2, 4, 5, 8, 11], &[3, 4, 5, 6, 9, 12]];

/// Analog input pin for an ADC, by breakout jack or `ainN`; 0 = off. Jacks follow ADI's reference wiring,
/// which the driver uses: Component Y/Pr/Pb = Ain4/5/6, S-video Y/C = Ain10/12, CVBS = Ain11.
pub fn parse_ain(s: &str) -> Result<u8> {
    let l = s.to_ascii_lowercase();
    Ok(match l.as_str() {
        "off" | "none" => 0,
        "cvbs" => 11,
        "yc-y" | "svideo-y" => 10,
        "yc-c" | "svideo-c" => 12,
        "comp-y" | "y" => 4,
        "comp-pr" | "pr" => 5,
        "comp-pb" | "pb" => 6,
        _ => {
            let num = l.strip_prefix("ain").with_context(|| format!("unknown ADC source '{s}'"))?;
            let n: u8 = num.parse().with_context(|| format!("bad Ain number in '{s}'"))?;
            if !(1..=12).contains(&n) {
                bail!("Ain number must be 1..12, got {n}");
            }
            n
        }
    })
}

/// Check that each ADC can reach its pin; names the ADCs that can when it cannot.
pub fn check_reach(adc: [u8; 3]) -> Result<()> {
    for (i, &pin) in adc.iter().enumerate() {
        if pin != 0 && !REACH[i].contains(&pin) {
            let able: Vec<String> = (0..3).filter(|&k| REACH[k].contains(&pin)).map(|k| format!("ADC{k}")).collect();
            bail!("ADC{i} cannot reach Ain{pin}; it can be routed to {}", if able.is_empty() { "no captured ADC".into() } else { able.join(", ") });
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Op {
    Write { map: Map, reg: u8, val: u8 },
    /// Read-modify-write of the bits in `mask`.
    Rmw { map: Map, reg: u8, mask: u8, val: u8 },
    /// Consecutive registers in one I2C transfer. Needed where the chip latches a block on its last
    /// byte (CP offsets 0x77..0x7A: single-byte writes are ignored) or the order matters (PLL, gain).
    Seq { map: Map, reg: u8, vals: Vec<u8> },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    pub op: Op,
    pub why: String,
}

fn step(op: Op, why: impl Into<String>) -> Step {
    Step { op, why: why.into() }
}

/// CP offsets A = 0x200, B = C = 0x300: all three channels near mid-scale. A adds as is; B and C are
/// centred on 0x200 and move in 2-code steps (measured).
pub const OFFSET_MID: [u16; 3] = [0x200, 0x300, 0x300];

/// The raw-capture recipe (applied while the CP map is still at its default address).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Recipe {
    /// ADC0..2 input pins (see `parse_ain`).
    pub adc: [u8; 3],
    /// Free-run clock: LLC = pll_div x 28.63636 MHz / fr_ll, frame = lines lines.
    pub pll_div: u16,
    pub fr_ll: u16,
    pub lines: u16,
    /// IO 0x30 bit 7 (VOLTAGE_CLAMP_EN; ADV7604 name, confirmed on the ADV7842 by measurement).
    pub clamp: bool,
    /// User writes `(map, reg, val, mask)`; mask 0xFF = whole register.
    pub extra: Vec<(Map, u8, u8, u8)>,
}

impl Recipe {
    pub fn steps(&self) -> Vec<Step> {
        let mut v = Vec::new();
        let [a0, a1, a2] = self.adc;
        let mut pdn_mask = 0u8;
        for (i, a) in self.adc.iter().enumerate() {
            if *a != 0 {
                pdn_mask |= (1 << i) | (1 << (i + 4));
            }
        }
        v.push(step(Op::Rmw { map: Map::Afe, reg: 0x00, mask: pdn_mask, val: 0 }, "power up the used ADCs and their clocks"));
        v.push(step(Op::Write { map: Map::Afe, reg: 0x01, val: 0x06 }, "AFE 0x01 = 0x06, as the lib's component setup"));
        v.push(step(Op::Rmw { map: Map::Afe, reg: 0x02, mask: 0x80, val: 0x80 }, "ADC_SWITCH_MAN = 1 (manual ADC input mux)"));
        v.push(step(Op::Write { map: Map::Afe, reg: 0x03, val: (a0 << 4) | a1 }, format!("ADC0 <- Ain{a0}, ADC1 <- Ain{a1}")));
        v.push(step(Op::Rmw { map: Map::Afe, reg: 0x04, mask: 0xF0, val: a2 << 4 }, format!("ADC2 <- Ain{a2}")));

        v.push(step(Op::Write { map: Map::Io, reg: 0x00, val: 0x07 }, "VID_STD = 0x07 (auto graphics)"));
        v.push(step(Op::Write { map: Map::Io, reg: 0x01, val: 0x82 }, "ADC_HDMI_SIMULT_MODE = 1, PRIM_MODE = 2 (graphics on the ADCs)"));
        // ADI "Register Settings Recommendations", digitizer block (as mainline adv7842.c).
        for (map, reg, val, why) in [
            (Map::Afe, 0x0C, 0x1F, "ADI recommended (digitizer): ADC range"),
            (Map::Afe, 0x12, 0x63, "ADI recommended (digitizer): noise shaping"),
            (Map::Cp, 0x3E, 0x04, "ADI recommended (graphics): CP core pre-gain"),
            (Map::Cp, 0x40, 0x5C, "ADI recommended (graphics): CP core pre-gain"),
            (Map::Cp, 0xC3, 0x39, "ADI recommended (graphics): CP coast control"),
        ] {
            v.push(step(Op::Write { map, reg, val }, why));
        }

        let (pll, fr_ll, lines) = (self.pll_div, self.fr_ll, self.lines);
        v.push(step(
            Op::Seq { map: Map::Io, reg: 0x16, vals: vec![0x80 | ((pll >> 8) & 0x1F) as u8, (pll & 0xFF) as u8] },
            format!("PLL_DIV_MAN_EN = 1, PLL_DIV_RATIO = {pll}"),
        ));
        v.push(step(
            Op::Rmw { map: Map::Cp, reg: 0x8F, mask: 0x07, val: ((fr_ll >> 8) & 0x07) as u8 },
            format!("CH1_FR_LL[10:8] (line = {fr_ll} crystal clocks)"),
        ));
        v.push(step(Op::Write { map: Map::Cp, reg: 0x90, val: (fr_ll & 0xFF) as u8 }, "CH1_FR_LL[7:0]"));
        v.push(step(
            Op::Seq { map: Map::Cp, reg: 0xAB, vals: vec![(lines >> 4) as u8, ((lines & 0x0F) << 4) as u8] },
            format!("CP_LCOUNT_MAX = {lines} lines per frame"),
        ));
        v.push(step(Op::Rmw { map: Map::Cp, reg: 0xBF, mask: 0x07, val: 0x01 }, "CP_FORCE_FREERUN = 1, CP_DEF_COL_AUTO = 0"));

        v.push(step(Op::Write { map: Map::Io, reg: 0x02, val: 0x12 }, "RGB full range in, RGB out (CSC pass-through)"));
        v.push(step(Op::Rmw { map: Map::Io, reg: 0x05, mask: 0x08, val: 0x00 }, "DATA_BLANK_EN = 0 (real samples during blanking)"));
        v.push(step(Op::Rmw { map: Map::Cp, reg: 0xBD, mask: 0x10, val: 0x10 }, "DPP_BYPASS_EN = 1"));
        v.push(step(Op::Rmw { map: Map::Afe, reg: 0x05, mask: 0x07, val: 0x00 }, "anti-alias filters ADC0-2 off"));
        v.push(step(Op::Seq { map: Map::Cp, reg: 0x6C, vals: vec![0xE0, 0, 0, 0, 0] }, "digital fine clamp manual, 0 subtracted"));
        v.push(step(Op::Seq { map: Map::Cp, reg: 0x73, vals: gain_bytes(0x100, 0x100, 0x100) }, "manual gain 1.0 on A/B/C"));
        let [oa, ob, oc] = OFFSET_MID;
        v.push(step(Op::Seq { map: Map::Cp, reg: 0x77, vals: offset_bytes(oa, ob, oc) }, "CP offsets: channels near mid-scale"));
        v.push(step(
            Op::Rmw { map: Map::Io, reg: 0x30, mask: 0x80, val: if self.clamp { 0x80 } else { 0 } },
            format!("analog voltage clamp {}", if self.clamp { "on" } else { "off" }),
        ));
        for &(map, reg, val, mask) in &self.extra {
            let op = if mask == 0xFF { Op::Write { map, reg, val } } else { Op::Rmw { map, reg, mask, val } };
            v.push(step(op, "user --set"));
        }
        v
    }
}

/// CP 0x73..0x76, same packing as mainline `adv7842_set_gain` (0x100 = 1.0).
pub fn gain_bytes(a: u16, b: u16, c: u16) -> Vec<u8> {
    vec![
        0x80 | 0x40 | ((a & 0x3F0) >> 4) as u8,
        (((a & 0x00F) << 4) | ((b & 0x3C0) >> 6)) as u8,
        (((b & 0x03F) << 2) | ((c & 0x300) >> 8)) as u8,
        (c & 0x0FF) as u8,
    ]
}

/// CP 0x77..0x7A, same packing as mainline `adv76xx_set_offset`; CP_PREC (0x77[7:6]) = 3 as the lib leaves it.
pub fn offset_bytes(a: u16, b: u16, c: u16) -> Vec<u8> {
    vec![
        0xC0 | ((a & 0x3F0) >> 4) as u8,
        (((a & 0x00F) << 4) | ((b & 0x3C0) >> 6)) as u8,
        (((b & 0x03F) << 2) | ((c & 0x300) >> 8)) as u8,
        (c & 0x0FF) as u8,
    ]
}

/// Registers worth printing in probe/status output, with a short meaning.
pub const WATCH: &[(Map, u8, &str)] = &[
    (Map::Io, 0x00, "VID_STD"),
    (Map::Io, 0x01, "SIMULT[7] / PRIM_MODE[3:0]"),
    (Map::Io, 0x02, "INP_COLOR_SPACE[7:4] / RGB_OUT[1]"),
    (Map::Io, 0x03, "OP_FORMAT_SEL (0x42 = 36-bit 4:4:4 SDR)"),
    (Map::Io, 0x05, "DATA_BLANK_EN[3]"),
    (Map::Io, 0x07, "SYNC_CH1 HS/VS select (0x7F = HDMI)"),
    (Map::Io, 0x16, "PLL_DIV_MAN_EN[7] / RATIO[12:8]"),
    (Map::Io, 0x17, "PLL_DIV_RATIO[7:0]"),
    (Map::Io, 0x30, "VOLTAGE_CLAMP_EN[7] (measured) / CURRENT_CLAMP_EN[3] / PIXBUS_MSB_TO_LSB_REORDER[4]"),
    (Map::Io, 0x42, "CP lock status (raw)"),
    (Map::Afe, 0x00, "PDN_ADC_CLKx[7:4] / PDN_ADCx[3:0]"),
    (Map::Afe, 0x01, ""),
    (Map::Afe, 0x02, "ADC_SWITCH_MAN[7] / AIN_SEL[2:0]"),
    (Map::Afe, 0x03, "ADC0_SW[7:4] / ADC1_SW[3:0]"),
    (Map::Afe, 0x04, "ADC2_SW[7:4] / ADC3_SW[3:0]"),
    (Map::Afe, 0x05, "AA_FILTER_EN[3:0]"),
    (Map::Afe, 0x0C, "undocumented: ADC range / CP core gain (ADI: 0x1F digitizer, 0x0D HDMI)"),
    (Map::Afe, 0x12, "undocumented: ADC noise shaping (ADI: 0x63 digitizer, 0xFB HDMI)"),
    (Map::Cp, 0x6C, "CLMP_A_MAN[7] BC_MAN[6] FREEZE[5] A[11:8]"),
    (Map::Cp, 0x73, "GAIN_MAN[7] AGC_MAN[6] A_GAIN[9:4]"),
    (Map::Cp, 0x3E, "CP core pre-gain (ADI: 0x04 graphics, 0x00 HDMI)"),
    (Map::Cp, 0x40, "CP core pre-gain (ADI: 0x5C graphics)"),
    (Map::Cp, 0x77, "CP_PREC[7:6] / offset A[9:4]"),
    (Map::Cp, 0x8F, "CH1_FR_LL[10:8]"),
    (Map::Cp, 0x90, "CH1_FR_LL[7:0]"),
    (Map::Cp, 0xAB, "CP_LCOUNT_MAX[11:4]"),
    (Map::Cp, 0xAC, "CP_LCOUNT_MAX[3:0]"),
    (Map::Cp, 0xB1, "CH1_STDI_DVALID[7]"),
    (Map::Cp, 0xB8, "CH1_FCL[12:8]"),
    (Map::Cp, 0xB9, "CH1_FCL[7:0]"),
    (Map::Cp, 0xBD, "DPP_BYPASS_EN[4]"),
    (Map::Cp, 0xC3, "CP coast control (ADI: 0x39 graphics, 0x33 component/HDMI)"),
    (Map::Cp, 0xC5, "CLAMP_AVG_FCTR[7:6] (digital clamp IIR)"),
    (Map::Cp, 0xC8, "CP_DFC_POS_START[7:0] digital fine clamp window start (lib writes per timing)"),
    (Map::Cp, 0xBF, "DEF_COL_MAN[2] DEF_COL_AUTO[1] FORCE_FREERUN[0]"),
    (Map::Cp, 0xFF, "CP_FREE_RUN[4] (status)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_unity_matches_mainline() {
        assert_eq!(gain_bytes(0x100, 0x100, 0x100), vec![0xD0, 0x04, 0x01, 0x00]);
    }

    #[test]
    fn reach() {
        assert!(check_reach([4, 5, 6]).is_ok(), "component Y/Pr/Pb");
        assert!(check_reach([10, 11, 12]).is_ok(), "S-video Y, CVBS, S-video C");
        assert!(check_reach([6, 0, 0]).is_err(), "Pb only on ADC2");
        assert!(check_reach([0, 0, 0]).is_ok());
    }

    #[test]
    fn ain_names() {
        assert_eq!(parse_ain("cvbs").unwrap(), 11);
        assert_eq!(parse_ain("ain3").unwrap(), 3);
        assert!(parse_ain("ain13").is_err());
    }

    #[test]
    fn recipe_encodes_registers() {
        let r = Recipe { adc: [4, 5, 6], pll_div: 1936, fr_ll: 1386, lines: 2048, clamp: false, extra: vec![] };
        let steps = r.steps();
        let find = |m: Map, reg: u8| {
            steps.iter().find_map(|s| match &s.op {
                Op::Write { map, reg: r, val } if *map == m && *r == reg => Some(vec![*val]),
                Op::Seq { map, reg: r, vals } if *map == m && *r == reg => Some(vals.clone()),
                _ => None,
            })
        };
        assert_eq!(find(Map::Afe, 0x03), Some(vec![0x45]));
        assert_eq!(find(Map::Io, 0x16), Some(vec![0x87, 0x90]));
        assert_eq!(find(Map::Cp, 0x90), Some(vec![0x6A]));
        assert_eq!(find(Map::Cp, 0xAB), Some(vec![0x80, 0x00]));
        // the offsets that centred all three channels on the card
        assert_eq!(find(Map::Cp, 0x77), Some(vec![0xE0, 0x0C, 0x03, 0x00]));
    }
}
