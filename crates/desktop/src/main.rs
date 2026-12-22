#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod autostart;
mod discord;
mod fetch;
mod leveling;
mod looks;
mod media_keys;
mod playback;
mod queue;
mod secrets;
mod style;
mod update;
mod windows;
mod worker;

// Generated code is outside our control.
mod ui {
    #![allow(clippy::all, unsafe_code)]
    slint::include_modules!();
}
use ui::*;

use std::path::PathBuf;

use anyhow::{Context, Result};
use catbox_core::Endpoints;
use clap::Parser;

/// Player for a music library on catbox.moe.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Where the library and downloads are kept.
    #[arg(long, env = "CATBOX_PLAYER_DIR")]
    data_dir: Option<PathBuf>,
    /// Test server used instead of catbox.moe.
    #[arg(long, env = "CATBOX_PLAYER_SERVER", hide = true)]
    server: Option<String>,
    /// Start near the clock, without a window.
    #[arg(long)]
    hidden: bool,
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Catbox Player")
            .set_description(format!("{error:#}"))
            .show();
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let dir = match cli.data_dir {
        Some(dir) => dir,
        None => dirs::data_dir()
            .context("cannot find the data folder, use --data-dir")?
            .join("catbox-player"),
    };
    catbox_core::account::create_private_dir(&dir)?;
    let endpoints = cli.server.map_or_else(Endpoints::default, |url| Endpoints {
        site: url.clone(),
        files: url,
    });
    app::run(&dir, endpoints, cli.hidden)
}
