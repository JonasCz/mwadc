//! mwadc: probing and raw-ADC capture experiments for the Magewell Pro Capture HDMI.
//! See docs/12-test-tooling-and-next-steps.md.

// The register/session helpers are only used by the Windows hardware commands.
#![cfg_attr(not(windows), allow(dead_code))]

mod adv7842;
mod alias;
mod analyze;
mod bus;
mod cli;
mod fourcc;
mod session;
mod timing;
#[cfg(windows)]
mod win;

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use clap::Parser;

use cli::{Cli, Cmd};

/// Set by Ctrl-C; long-running loops check it and stop cleanly (journal saved, buffers unpinned).
pub static STOP: AtomicBool = AtomicBool::new(false);

pub fn stopped() -> bool {
    STOP.load(Ordering::Relaxed)
}

fn main() {
    let _ = ctrlc::set_handler(|| {
        if STOP.swap(true, Ordering::Relaxed) {
            std::process::exit(130);
        }
        eprintln!("stopping (Ctrl-C again to abort immediately)");
    });
    if let Err(e) = run(Cli::parse()) {
        say!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.cmd {
        Cmd::Plan { width, lines, rates } => {
            say!("free-run plans for {width} samples/line, {lines} lines/frame (crystal {} Hz):", timing::XTAL_HZ);
            for r in rates {
                match timing::plan_freerun(width, lines, r) {
                    Ok(p) => say!("  {}", p.describe()),
                    Err(e) => say!("  {:.6} MSPS: {e}", r / 1e6),
                }
            }
            Ok(())
        }
        Cmd::Analyze(a) => analyze::run(
            &a.dir,
            &analyze::Opts {
                field: a.field,
                tone_hz: a.tone,
                rate_hz: a.rate,
                export: a.export,
                line_dc: a.line_dc,
                max_frames: a.max_frames,
            },
        ),
        #[cfg(windows)]
        cmd => win::cmd::dispatch(&cli.dev, cmd),
        #[cfg(not(windows))]
        _ => anyhow::bail!("this command talks to the card and only runs on Windows; `plan` and `analyze` work everywhere"),
    }
}
