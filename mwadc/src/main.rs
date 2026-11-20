//! mwadc: raw ADC capture with the Magewell Pro Capture HDMI on its stock driver and firmware.
//! See docs/12-mwadc.md.

// The register/session helpers are only used by the Windows hardware commands.
#![cfg_attr(not(windows), allow(dead_code))]

mod adv7842;
mod alias;
mod bus;
mod cli;
mod export;
mod fourcc;
mod session;
mod timing;
#[cfg(windows)]
mod win;

use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use clap::Parser;

use cli::{Cli, Cmd};

/// Set by Ctrl-C; long-running loops check it and stop cleanly (buffers unpinned, card restored).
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
        Cmd::Export(a) => export::run(&a.dir, &a.kind, a.max_frames),
        #[cfg(windows)]
        cmd => win::cmd::dispatch(&cli.dev, cmd),
        #[cfg(not(windows))]
        _ => anyhow::bail!("this command talks to the card and only runs on Windows; `export` works everywhere"),
    }
}
