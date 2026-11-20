//! ADV7842 register maps and the register-level recipe that turns the CP into a raw
//! three-channel digitizer (docs 03 §4, 11 §7 and §14.2). Register positions are from
//! UG-214; the per-input values the Magewell lib writes are in doc 11 §3.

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

/// Analog input pin for an ADC, by bracket connector (lib routing, doc 11 §3) or `ainN`.
/// `Some(0)` disconnects the ADC, `None` leaves the lib's routing alone.
pub fn parse_ain(s: &str) -> Result<Option<u8>> {
    let l = s.to_ascii_lowercase();
    let n = match l.as_str() {
        "keep" => return Ok(None),
        "off" | "none" => 0,
        "cvbs" => 11,
        "yc-y" | "svideo-y" | "s-video-y" => 10,
        "yc-c" | "svideo-c" | "s-video-c" => 12,
        "comp-y" | "y" => 4,
        "comp-pb" | "pb" => 5,
        "comp-pr" | "pr" => 6,
        _ => {
            let num = l
                .strip_prefix("ain")
                .with_context(|| format!("unknown ADC source '{s}'"))?;
            let n: u8 = num.parse().with_context(|| format!("bad Ain number in '{s}'"))?;
            if !(1..=12).contains(&n) {
                bail!("Ain number must be 1..12, got {n}");
            }
            n
        }
    };
    Ok(Some(n))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Op {
    Write { map: Map, reg: u8, val: u8 },
    /// Read-modify-write of the bits in `mask`.
    Rmw { map: Map, reg: u8, mask: u8, val: u8 },
    /// Consecutive registers in one I2C transfer (registers that must be written in order
    /// with no other access in between: PLL 0x16/0x17, clamp 0x6C..0x70, gain 0x73..0x76).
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

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Clamp {
    Keep,
    /// Fine clamp loop runs (lib default; wrong for sync-less RF).
    Auto,
    /// Freeze the loop at its current value.
    Freeze,
    /// Manual 12-bit values subtracted from A/B/C (0 = pass the AC-coupled RF around mid-scale).
    Manual([u16; 3]),
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Gain {
    Keep,
    /// 10-bit digital gains, 0x100 = 1.0 (mainline adv7842.c uses 0x100 for "auto").
    Manual([u16; 3]),
}

/// CP output offsets (CP 0x77..0x7A). Measured on hardware: A is added as is (0 = none), B and C are
/// centred on 0x200 (chroma-style). The block only takes effect when all four bytes are written in
/// one transfer; a single-byte write to 0x77 is ignored.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Offset {
    Keep,
    Manual([u16; 3]),
}

/// A = 0x200, B = C = 0x300: puts all three channels near mid-scale (code ~500) in graphics mode, so an
/// AC-coupled signal swings both ways instead of being clipped at black (code 0).
pub const OFFSET_MID: [u16; 3] = [0x200, 0x300, 0x300];

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Aa {
    Keep,
    Off,
    On,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Clock {
    Keep,
    /// CP PLL locked to the incoming HS (HDMI donor's syncs on sync channel 1): LLC = pll_div x line rate.
    LineLocked { pll_div: u16 },
    /// CP forced to free-run from the 28.636 MHz crystal: line = fr_ll crystal clocks,
    /// LLC = pll_div x line rate, frame = lines lines.
    FreeRun { pll_div: u16, fr_ll: u16, lines: u16 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RawConfig {
    /// ADC0..2 input pins (see `parse_ain`).
    pub adc: [Option<u8>; 3],
    /// IO 0x00 = 0x07 / IO 0x01 = 0x82: CP processes the ADCs in graphics mode, ADC/HDMI
    /// simultaneous mode kept (doc 11 §14.2 step 2).
    pub to_graphics: bool,
    pub io02: Option<u8>,
    pub clear_data_blank: bool,
    pub dpp_bypass: bool,
    pub aa: Aa,
    pub clamp: Clamp,
    pub gain: Gain,
    pub offset: Offset,
    pub clock: Clock,
    /// Analog voltage clamp measurement window (UG-206 CP_ANVC_POS_START[12:0] /
    /// CP_ANVC_POS_DURATION[7:0], "New Clamping Scheme"); None = leave as is.
    pub anvc: Option<(u16, u8)>,
    /// IO 0x30[7] / IO 0x30[3]: VOLTAGE_CLAMP_EN / CURRENT_CLAMP_EN. Documented for the ADV7604
    /// (same register, same 0x88 default); on the ADV7842 only stubbed in ADI's API library.
    pub voltage_clamp: Option<bool>,
    pub current_clamp: Option<bool>,
    /// User writes `(map, reg, val, mask)`; mask 0xFF = whole register, otherwise read-modify-write.
    pub extra: Vec<(Map, u8, u8, u8)>,
}

impl RawConfig {
    /// Register writes in application order: routing and power, mode, clock, CP processing,
    /// then user extras.
    pub fn steps(&self) -> Vec<Step> {
        let mut v = Vec::new();

        let used: Vec<usize> = (0..3).filter(|&i| matches!(self.adc[i], Some(n) if n != 0)).collect();
        if !used.is_empty() {
            let mut pdn_mask = 0u8;
            for &i in &used {
                pdn_mask |= (1 << i) | (1 << (i + 4));
            }
            v.push(step(
                Op::Rmw { map: Map::Afe, reg: 0x00, mask: pdn_mask, val: 0 },
                "AFE 0x00: power up the used ADCs and their clocks (PDN_ADCx, PDN_ADC_CLKx)",
            ));
            v.push(step(
                Op::Write { map: Map::Afe, reg: 0x01, val: 0x06 },
                "AFE 0x01 = 0x06, as the lib's VGA/component setup (doc 11 §14.2)",
            ));
        }
        if self.adc.iter().any(|a| a.is_some()) {
            v.push(step(
                Op::Rmw { map: Map::Afe, reg: 0x02, mask: 0x80, val: 0x80 },
                "ADC_SWITCH_MAN = 1 (manual ADC input mux)",
            ));
            if let (Some(a0), Some(a1)) = (self.adc[0], self.adc[1]) {
                v.push(step(
                    Op::Write { map: Map::Afe, reg: 0x03, val: (a0 << 4) | a1 },
                    format!("ADC0 <- Ain{a0}, ADC1 <- Ain{a1}"),
                ));
            } else {
                if let Some(a0) = self.adc[0] {
                    v.push(step(Op::Rmw { map: Map::Afe, reg: 0x03, mask: 0xF0, val: a0 << 4 }, format!("ADC0 <- Ain{a0}")));
                }
                if let Some(a1) = self.adc[1] {
                    v.push(step(Op::Rmw { map: Map::Afe, reg: 0x03, mask: 0x0F, val: a1 }, format!("ADC1 <- Ain{a1}")));
                }
            }
            if let Some(a2) = self.adc[2] {
                v.push(step(Op::Rmw { map: Map::Afe, reg: 0x04, mask: 0xF0, val: a2 << 4 }, format!("ADC2 <- Ain{a2}")));
            }
        }

        if self.to_graphics {
            v.push(step(Op::Write { map: Map::Io, reg: 0x00, val: 0x07 }, "VID_STD = 0x07 (auto graphics)"));
            v.push(step(
                Op::Write { map: Map::Io, reg: 0x01, val: 0x82 },
                "ADC_HDMI_SIMULT_MODE = 1, PRIM_MODE = 2 (graphics on the ADCs)",
            ));
            // ADI "Register Settings Recommendations" digitizer block, as mainline adv7842.c
            // select_input() applies for RGB/component (HDMI mode resets AFE 0x0C/0x12 to 0x0D/0xFB).
            for (map, reg, val, why) in [
                (Map::Afe, 0x0C, 0x1F, "ADI recommended (digitizer): ADC range improvement / CP core gain"),
                (Map::Afe, 0x12, 0x63, "ADI recommended (digitizer): ADC range improvement / noise shaping filter"),
                (Map::Cp, 0x3E, 0x04, "ADI recommended (graphics): CP core pre-gain"),
                (Map::Cp, 0x40, 0x5C, "ADI recommended (graphics): CP core pre-gain"),
                (Map::Cp, 0xC3, 0x39, "ADI recommended (graphics): CP coast control"),
            ] {
                v.push(step(Op::Write { map, reg, val }, why));
            }
        }

        match self.clock {
            Clock::Keep => {}
            Clock::LineLocked { pll_div } => {
                v.push(pll_step(pll_div));
                v.push(step(
                    Op::Rmw { map: Map::Cp, reg: 0xBF, mask: 0x07, val: 0x00 },
                    "CP_FORCE_FREERUN = 0, CP_DEF_COL_AUTO = 0 (line-locked)",
                ));
            }
            Clock::FreeRun { pll_div, fr_ll, lines } => {
                v.push(pll_step(pll_div));
                v.push(step(
                    Op::Rmw { map: Map::Cp, reg: 0x8F, mask: 0x07, val: ((fr_ll >> 8) & 0x07) as u8 },
                    format!("CH1_FR_LL[10:8] (line = {fr_ll} crystal clocks)"),
                ));
                v.push(step(Op::Write { map: Map::Cp, reg: 0x90, val: (fr_ll & 0xFF) as u8 }, "CH1_FR_LL[7:0]"));
                v.push(step(
                    Op::Seq { map: Map::Cp, reg: 0xAB, vals: vec![(lines >> 4) as u8, ((lines & 0x0F) << 4) as u8] },
                    format!("CP_LCOUNT_MAX = {lines} lines per frame"),
                ));
                v.push(step(
                    Op::Rmw { map: Map::Cp, reg: 0xBF, mask: 0x07, val: 0x01 },
                    "CP_FORCE_FREERUN = 1, CP_DEF_COL_AUTO = 0 (live samples while free-running)",
                ));
            }
        }

        if let Some(x) = self.io02 {
            v.push(step(
                Op::Write { map: Map::Io, reg: 0x02, val: x },
                format!("IO 0x02 = {x:#04x} (INP_COLOR_SPACE / RGB_OUT: 0x12 = RGB full in, RGB out)"),
            ));
        }
        if self.clear_data_blank {
            v.push(step(
                Op::Rmw { map: Map::Io, reg: 0x05, mask: 0x08, val: 0x00 },
                "DATA_BLANK_EN = 0 (real samples during H/V blanking)",
            ));
        }
        if self.dpp_bypass {
            v.push(step(Op::Rmw { map: Map::Cp, reg: 0xBD, mask: 0x10, val: 0x10 }, "DPP_BYPASS_EN = 1"));
        }
        match self.aa {
            Aa::Keep => {}
            Aa::Off => v.push(step(Op::Rmw { map: Map::Afe, reg: 0x05, mask: 0x07, val: 0x00 }, "AA filters ADC0-2 off")),
            Aa::On => v.push(step(Op::Rmw { map: Map::Afe, reg: 0x05, mask: 0x07, val: 0x07 }, "AA filters ADC0-2 on")),
        }
        match self.clamp {
            Clamp::Keep => {}
            Clamp::Auto => v.push(step(Op::Rmw { map: Map::Cp, reg: 0x6C, mask: 0xE0, val: 0x00 }, "digital fine clamp: automatic")),
            Clamp::Freeze => v.push(step(Op::Rmw { map: Map::Cp, reg: 0x6C, mask: 0x20, val: 0x20 }, "CLMP_FREEZE = 1")),
            Clamp::Manual([a, b, c]) => v.push(step(
                Op::Seq { map: Map::Cp, reg: 0x6C, vals: clamp_bytes(a, b, c) },
                format!("CLMP_A_MAN = CLMP_BC_MAN = CLMP_FREEZE = 1, clamp A/B/C = {a:#x}/{b:#x}/{c:#x}"),
            )),
        }
        if let Gain::Manual([a, b, c]) = self.gain {
            v.push(step(
                Op::Seq { map: Map::Cp, reg: 0x73, vals: gain_bytes(a, b, c) },
                format!("GAIN_MAN = AGC_MODE_MAN = 1, gain A/B/C = {a:#x}/{b:#x}/{c:#x} (0x100 = 1.0)"),
            ));
        }
        if let Offset::Manual([a, b, c]) = self.offset {
            v.push(step(
                Op::Seq { map: Map::Cp, reg: 0x77, vals: offset_bytes(a, b, c) },
                format!("CP offsets A/B/C = {a:#x}/{b:#x}/{c:#x} (written as one block, else not latched)"),
            ));
        }
        if let Some(on) = self.voltage_clamp {
            v.push(step(
                Op::Rmw { map: Map::Io, reg: 0x30, mask: 0x80, val: if on { 0x80 } else { 0 } },
                format!("VOLTAGE_CLAMP_EN = {} (ADV7604 bit; undocumented on the ADV7842)", on as u8),
            ));
        }
        if let Some(on) = self.current_clamp {
            v.push(step(
                Op::Rmw { map: Map::Io, reg: 0x30, mask: 0x08, val: if on { 0x08 } else { 0 } },
                format!("CURRENT_CLAMP_EN = {} (ADV7604 bit; undocumented on the ADV7842)", on as u8),
            ));
        }
        if let Some((start, dur)) = self.anvc {
            v.extend(anvc_steps(start, dur));
        }
        for &(map, reg, val, mask) in &self.extra {
            let op = if mask == 0xFF { Op::Write { map, reg, val } } else { Op::Rmw { map, reg, mask, val } };
            v.push(step(op, "user --set"));
        }
        v
    }
}

fn pll_step(pll_div: u16) -> Step {
    step(
        Op::Seq {
            map: Map::Io,
            reg: 0x16,
            vals: vec![0x80 | ((pll_div >> 8) & 0x1F) as u8, (pll_div & 0xFF) as u8],
        },
        format!("PLL_DIV_MAN_EN = 1, PLL_DIV_RATIO = {pll_div}"),
    )
}

/// CP_ANVC_POS_START[12:0] = CP 0xC9[7] : 0xCA[7:4] : 0xC6, CP_ANVC_POS_DURATION = CP 0xC7 (UG-206).
pub fn anvc_steps(start: u16, duration: u8) -> Vec<Step> {
    vec![
        step(Op::Rmw { map: Map::Cp, reg: 0xC9, mask: 0x80, val: ((start >> 5) & 0x80) as u8 }, "CP_ANVC_POS_START[12]"),
        step(Op::Rmw { map: Map::Cp, reg: 0xCA, mask: 0xF0, val: ((start >> 4) & 0xF0) as u8 }, "CP_ANVC_POS_START[11:8]"),
        step(
            Op::Write { map: Map::Cp, reg: 0xC6, val: (start & 0xFF) as u8 },
            format!("CP_ANVC_POS_START[7:0] (analog voltage clamp window start = {start})"),
        ),
        step(
            Op::Write { map: Map::Cp, reg: 0xC7, val: duration },
            format!("CP_ANVC_POS_DURATION = {duration} (analog voltage clamp window length)"),
        ),
    ]
}

/// CP 0x6C..0x70 (UG-214: CLMP_A[11:0] at 0x6C[3:0]/0x6D, CLMP_B at 0x6E/0x6F[7:4], CLMP_C at 0x6F[3:0]/0x70).
pub fn clamp_bytes(a: u16, b: u16, c: u16) -> Vec<u8> {
    vec![
        0xE0 | ((a >> 8) & 0x0F) as u8,
        (a & 0xFF) as u8,
        ((b >> 4) & 0xFF) as u8,
        (((b & 0x0F) << 4) as u8) | ((c >> 8) & 0x0F) as u8,
        (c & 0xFF) as u8,
    ]
}

/// CP 0x73..0x76, same packing as mainline `adv7842_set_gain`.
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
    (Map::Io, 0x30, "VOLTAGE_CLAMP_EN[7]? CURRENT_CLAMP_EN[3]? (ADV7604 layout) / PIXBUS_MSB_TO_LSB_REORDER[4]"),
    (Map::Io, 0x42, "CP lock status (raw)"),
    (Map::Io, 0x6A, "TMDS clk/PLL lock raw"),
    (Map::Afe, 0x00, "PDN_ADC_CLKx[7:4] / PDN_ADCx[3:0]"),
    (Map::Afe, 0x01, ""),
    (Map::Afe, 0x02, "ADC_SWITCH_MAN[7] / AIN_SEL[2:0]"),
    (Map::Afe, 0x03, "ADC0_SW[7:4] / ADC1_SW[3:0]"),
    (Map::Afe, 0x04, "ADC2_SW[7:4] / ADC3_SW[3:0]"),
    (Map::Afe, 0x05, "AA_FILTER_EN[3:0]"),
    (Map::Afe, 0x0C, "undocumented: ADC range / CP core gain (ADI: 0x1F digitizer, 0x0D HDMI)"),
    (Map::Afe, 0x12, "undocumented: ADC noise shaping (ADI: 0x63 digitizer, 0xFB HDMI)"),
    (Map::Afe, 0x15, "sync slicer source"),
    (Map::Afe, 0x16, "sync slice level"),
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
    (Map::Cp, 0xC6, "CP_ANVC_POS_START[7:0] analog voltage clamp window start"),
    (Map::Cp, 0xC7, "CP_ANVC_POS_DURATION analog voltage clamp window length"),
    (Map::Cp, 0xC8, "CP_DFC_POS_START[7:0] digital fine clamp window start (lib writes per timing)"),
    (Map::Cp, 0xC9, "ANVC_START[12] [7] / DFC_START[12] [6] / DIS_AUTO_PARAM_BUFF [0]"),
    (Map::Cp, 0xCA, "ANVC_START[11:8] [7:4] / DFC_START[11:8] [3:0]"),
    (Map::Cp, 0xBF, "DEF_COL_MAN[2] DEF_COL_AUTO[1] FORCE_FREERUN[0]"),
    (Map::Cp, 0xFF, "CP_FREE_RUN[4] (status)"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_packing_matches_ug214() {
        assert_eq!(clamp_bytes(0xABC, 0x123, 0x456), vec![0xEA, 0xBC, 0x12, 0x34, 0x56]);
    }

    #[test]
    fn gain_unity_matches_mainline() {
        // mainline adv7842_set_gain(manual, 0x100, 0x100, 0x100)
        assert_eq!(gain_bytes(0x100, 0x100, 0x100), vec![0xD0, 0x04, 0x01, 0x00]);
    }

    #[test]
    fn ain_names() {
        assert_eq!(parse_ain("cvbs").unwrap(), Some(11));
        assert_eq!(parse_ain("ain3").unwrap(), Some(3));
        assert_eq!(parse_ain("keep").unwrap(), None);
        assert!(parse_ain("ain13").is_err());
    }

    #[test]
    fn freerun_steps_encode_registers() {
        let cfg = RawConfig {
            adc: [Some(11), Some(10), Some(12)],
            to_graphics: true,
            io02: Some(0x12),
            clear_data_blank: true,
            dpp_bypass: true,
            aa: Aa::Off,
            clamp: Clamp::Manual([0, 0, 0]),
            gain: Gain::Manual([0x100; 3]),
            offset: Offset::Manual(OFFSET_MID),
            clock: Clock::FreeRun { pll_div: 720, fr_ll: 515, lines: 480 },
            anvc: Some((0x1ABC, 3)),
            voltage_clamp: Some(false),
            current_clamp: None,
            extra: vec![],
        };
        let steps = cfg.steps();
        let find = |m: Map, r: u8| {
            steps.iter().find_map(|s| match &s.op {
                Op::Write { map, reg, val } if *map == m && *reg == r => Some(vec![*val]),
                Op::Seq { map, reg, vals } if *map == m && *reg == r => Some(vals.clone()),
                _ => None,
            })
        };
        assert_eq!(find(Map::Afe, 0x03), Some(vec![0xBA]));
        assert_eq!(find(Map::Io, 0x16), Some(vec![0x82, 0xD0]));
        assert_eq!(find(Map::Cp, 0x90), Some(vec![0x03]));
        assert_eq!(find(Map::Cp, 0xAB), Some(vec![0x1E, 0x00]));
        assert_eq!(find(Map::Afe, 0x12), Some(vec![0x63]));
        // the values that centred all three channels on the card
        assert_eq!(find(Map::Cp, 0x77), Some(vec![0xE0, 0x0C, 0x03, 0x00]));
        assert_eq!(find(Map::Cp, 0xC6), Some(vec![0xBC]));
        assert_eq!(find(Map::Cp, 0xC7), Some(vec![3]));
        let rmw = |r: u8| {
            steps.iter().find_map(|s| match s.op {
                Op::Rmw { map: Map::Cp, reg, mask, val } if reg == r => Some((mask, val)),
                _ => None,
            })
        };
        assert_eq!(rmw(0xC9), Some((0x80, 0x80)));
        assert_eq!(rmw(0xCA), Some((0xF0, 0xA0)));
        let io30 = steps.iter().find_map(|s| match s.op {
            Op::Rmw { map: Map::Io, reg: 0x30, mask, val } => Some((mask, val)),
            _ => None,
        });
        assert_eq!(io30, Some((0x80, 0x00)));
    }
}
