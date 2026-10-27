//! Sample-clock arithmetic for the ADV7842 CP (doc 03 §3, doc 11 §16.5).
//!
//! F_LLC = PLL_DIV_RATIO x line rate. In forced free-run the line rate is
//! 28.63636 MHz / CH1_FR_LL, so F_LLC = PLL_DIV_RATIO x 28.63636 MHz / CH1_FR_LL.
//! For gapless capture the CP line must be exactly as wide as the FPGA capture window,
//! so PLL_DIV_RATIO = window width and only CH1_FR_LL is free.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

pub const XTAL_HZ: f64 = 28_636_360.0;

pub const FR_LL_MAX: u16 = 2047;
pub const PLL_DIV_MAX: u16 = 8191;
pub const LLC_MIN_HZ: f64 = 12.825e6;
pub const LLC_MAX_HZ: f64 = 170e6;
/// The lib's custom-timing limit; irrelevant once the lib's detection is out of the loop.
pub const LIB_PIXEL_LIMIT_HZ: f64 = 166e6;
/// Rough CP PLL HS range (graphics modes up to UXGA@85 ~ 106 kHz). Inferred, not datasheet.
pub const HS_MIN_HZ: f64 = 10e3;
pub const HS_MAX_HZ: f64 = 110e3;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClockPlan {
    pub pll_div: u16,
    pub fr_ll: u16,
    pub lines: u16,
    pub sample_rate_hz: f64,
    pub line_rate_hz: f64,
    pub frame_rate_hz: f64,
    pub target_hz: f64,
    pub error_ppm: f64,
    pub warnings: Vec<String>,
}

impl ClockPlan {
    fn new(pll_div: u16, fr_ll: u16, lines: u16, target_hz: f64) -> Self {
        let line = XTAL_HZ / fr_ll as f64;
        let rate = pll_div as f64 * line;
        let mut warnings = Vec::new();
        if !(LLC_MIN_HZ..=LLC_MAX_HZ).contains(&rate) {
            warnings.push(format!("LLC {:.3} MHz outside the ADV7842 range 12.825-170 MHz", rate / 1e6));
        }
        if !(HS_MIN_HZ..=HS_MAX_HZ).contains(&line) {
            warnings.push(format!(
                "line rate {:.2} kHz outside the assumed CP PLL HS range 10-110 kHz (unverified limit)",
                line / 1e3
            ));
        }
        if rate > LIB_PIXEL_LIMIT_HZ {
            warnings.push("above the lib's 166 MHz custom-timing limit (only matters if the lib must accept it)".into());
        }
        ClockPlan {
            pll_div,
            fr_ll,
            lines,
            sample_rate_hz: rate,
            line_rate_hz: line,
            frame_rate_hz: line / lines.max(1) as f64,
            target_hz,
            error_ppm: (rate - target_hz) / target_hz * 1e6,
            warnings,
        }
    }

    pub fn describe(&self) -> String {
        let mut s = format!(
            "PLL_DIV_RATIO={} CH1_FR_LL={} lines={} -> {:.6} MSPS (target {:.6}, {:+.0} ppm), line {:.3} kHz, frame {:.3} Hz",
            self.pll_div,
            self.fr_ll,
            self.lines,
            self.sample_rate_hz / 1e6,
            self.target_hz / 1e6,
            self.error_ppm,
            self.line_rate_hz / 1e3,
            self.frame_rate_hz
        );
        for w in &self.warnings {
            s.push_str("\n    warning: ");
            s.push_str(w);
        }
        s
    }
}

/// Free-run plan for a fixed line width (samples per line = capture window width).
pub fn plan_freerun(width: u16, lines: u16, target_hz: f64) -> Result<ClockPlan> {
    if width == 0 || width > PLL_DIV_MAX {
        bail!("width {width} must be 1..={PLL_DIV_MAX} (it becomes PLL_DIV_RATIO)");
    }
    let fr_ll = (width as f64 * XTAL_HZ / target_hz).round();
    if fr_ll < 1.0 || fr_ll > FR_LL_MAX as f64 {
        let lo = width as f64 * XTAL_HZ / FR_LL_MAX as f64;
        bail!(
            "{:.3} MSPS needs CH1_FR_LL={fr_ll}, outside 1..={FR_LL_MAX}; with width {width} the slowest free-run rate is {:.3} MSPS",
            target_hz / 1e6,
            lo / 1e6
        );
    }
    Ok(ClockPlan::new(width, fr_ll as u16, lines, target_hz))
}

/// Free-run plan that reproduces an existing line rate (HDMI donor timing) on the crystal grid.
pub fn plan_match_line(htotal: u16, lines: u16, line_hz: f64) -> Result<ClockPlan> {
    let fr_ll = (XTAL_HZ / line_hz).round();
    if fr_ll < 1.0 || fr_ll > FR_LL_MAX as f64 {
        bail!("line rate {:.3} kHz needs CH1_FR_LL={fr_ll}, outside 1..={FR_LL_MAX}", line_hz / 1e3);
    }
    Ok(ClockPlan::new(htotal, fr_ll as u16, lines, htotal as f64 * line_hz))
}

/// Pixel clock from SDK signal status (frame duration in 100 ns units).
pub fn pixel_clock_hz(cx_total: i32, cy_total: i32, frame_duration_100ns: u32, interlaced: bool) -> f64 {
    if frame_duration_100ns == 0 {
        return 0.0;
    }
    let lines_per_frame = cy_total as f64 * if interlaced { 0.5 } else { 1.0 };
    cx_total as f64 * lines_per_frame / (frame_duration_100ns as f64 * 1e-7)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc03_examples() {
        // doc 03 §3: CH1_FR_LL=1024, PLL_DIV=1431 -> 40.018 MHz
        let p = ClockPlan::new(1431, 1024, 525, 40e6);
        assert!((p.sample_rate_hz - 40.018e6).abs() < 2e3, "{}", p.sample_rate_hz);
        // 720-wide default template at ~40 MSPS
        let p = plan_freerun(720, 480, 40e6).unwrap();
        assert_eq!(p.fr_ll, 515);
        assert!((p.sample_rate_hz - 40.035e6).abs() < 1e3);
        assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    }

    #[test]
    fn out_of_range() {
        assert!(plan_freerun(720, 480, 5e6).is_err());
        let p = plan_freerun(720, 480, 100e6).unwrap();
        assert!(!p.warnings.is_empty(), "720-wide lines at 100 MSPS exceed the assumed HS range");
    }

    #[test]
    fn pixel_clock() {
        // 1080p60: 2200 x 1125 at 1/60 s
        let f = pixel_clock_hz(2200, 1125, 166_667, false);
        assert!((f - 148.5e6).abs() < 0.1e6);
    }
}
