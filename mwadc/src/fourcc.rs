//! Capture pixel formats and how to pull sample fields out of a pixel.
//!
//! The exact packing of RG10/Y16 on this card is unknown (doc 09 Q15). Fields are therefore
//! named by bit position, and `analyze` prints per-bit activity so the packing can be read off
//! a real capture.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

pub const fn fourcc(s: &[u8; 4]) -> u32 {
    (s[0] as u32) | (s[1] as u32) << 8 | (s[2] as u32) << 16 | (s[3] as u32) << 24
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Y16,
    Grey,
    Rgb24,
    Bgr24,
    Rgba,
    Bgra,
    Rgb10,
    Bgr10,
}

#[derive(Clone, Copy, Debug)]
pub struct Field {
    pub name: &'static str,
    pub lsb: u32,
    pub bits: u32,
}

const fn f(name: &'static str, lsb: u32, bits: u32) -> Field {
    Field { name, lsb, bits }
}

impl Format {
    pub fn parse(s: &str) -> Result<Format> {
        Ok(match s.to_ascii_lowercase().as_str() {
            "y16" => Format::Y16,
            "grey" | "gray" | "y8" | "y800" => Format::Grey,
            "rgb24" | "rgb" => Format::Rgb24,
            "bgr24" | "bgr" => Format::Bgr24,
            "rgba" => Format::Rgba,
            "bgra" => Format::Bgra,
            "rgb10" | "rg10" => Format::Rgb10,
            "bgr10" | "bg10" => Format::Bgr10,
            _ => bail!("unknown format '{s}' (y16, grey, rgb24, bgr24, rgba, bgra, rgb10, bgr10)"),
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Y16 => "y16",
            Format::Grey => "grey",
            Format::Rgb24 => "rgb24",
            Format::Bgr24 => "bgr24",
            Format::Rgba => "rgba",
            Format::Bgra => "bgra",
            Format::Rgb10 => "rgb10",
            Format::Bgr10 => "bgr10",
        }
    }

    pub fn fourcc(self) -> u32 {
        match self {
            Format::Y16 => fourcc(b"Y16 "),
            Format::Grey => fourcc(b"GREY"),
            Format::Rgb24 => fourcc(b"RGB "),
            Format::Bgr24 => fourcc(b"BGR "),
            Format::Rgba => fourcc(b"RGBA"),
            Format::Bgra => fourcc(b"BGRA"),
            Format::Rgb10 => fourcc(b"RG10"),
            Format::Bgr10 => fourcc(b"BG10"),
        }
    }

    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Format::Grey => 1,
            Format::Y16 => 2,
            Format::Rgb24 | Format::Bgr24 => 3,
            Format::Rgba | Format::Bgra | Format::Rgb10 | Format::Bgr10 => 4,
        }
    }

    /// True if the format carries all three CP channels (A/B/C = ADC0/1/2 in graphics mode).
    pub fn is_rgb(self) -> bool {
        !matches!(self, Format::Y16 | Format::Grey)
    }

    /// Sample fields within the little-endian pixel word, by position (not by colour name).
    pub fn fields(self) -> &'static [Field] {
        const W16: &[Field] = &[f("w16", 0, 16)];
        const B0: &[Field] = &[f("b0", 0, 8)];
        const B012: &[Field] = &[f("b0", 0, 8), f("b1", 8, 8), f("b2", 16, 8)];
        const TEN: &[Field] = &[f("lo10", 0, 10), f("mid10", 10, 10), f("hi10", 20, 10)];
        match self {
            Format::Y16 => W16,
            Format::Grey => B0,
            Format::Rgb24 | Format::Bgr24 | Format::Rgba | Format::Bgra => B012,
            Format::Rgb10 | Format::Bgr10 => TEN,
        }
    }

    pub fn min_stride(self, cx: usize) -> usize {
        (cx * self.bytes_per_pixel() + 3) & !3
    }
}

#[inline]
pub fn pixel_word(px: &[u8]) -> u32 {
    let mut w = 0u32;
    for (i, &b) in px.iter().enumerate().take(4) {
        w |= (b as u32) << (8 * i);
    }
    w
}

#[inline]
pub fn extract(word: u32, fld: &Field) -> u32 {
    (word >> fld.lsb) & ((1u64 << fld.bits) - 1) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fourcc_codes() {
        // MWFOURCC('R','G','1','0') from MWFOURCC.h
        assert_eq!(Format::Rgb10.fourcc(), 0x3031_4752);
        assert_eq!(Format::Y16.fourcc(), 0x2036_3159);
    }

    #[test]
    fn rg10_fields() {
        let w = pixel_word(&[0xFF, 0x03, 0x00, 0x3C]);
        let fl = Format::Rgb10.fields();
        assert_eq!(extract(w, &fl[0]), 0x3FF);
        assert_eq!(extract(w, &fl[1]), 0);
        assert_eq!(extract(w, &fl[2]), 0x3C0);
    }
}
