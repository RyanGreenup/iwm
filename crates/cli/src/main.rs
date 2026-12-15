//! Command line entry point for `iwm`.
//!
//! This crate stays thin: it parses arguments, calls into the
//! `iwm` library and prints the result.

mod args;

use std::error::Error;
use std::io::{self, Write};

use clap::{CommandFactory, Parser};

use iwm::add;

use crate::args::{Cli, Command, Format};

fn main() -> Result<(), Box<dyn Error>> {
    let cli = Cli::parse();
    let _ = (cli.git_dir, cli.token);
    match cli.command {
        #[cfg(target_os = "macos")]
        Command::Run => iwm::hotkeys::run_with_snapshot_timing(cli.verbose > 0)
            .map_err(|error| error.to_string())?,
        #[cfg(not(target_os = "macos"))]
        Command::Run => return Err("iwm run requires macOS".into()),
        #[cfg(target_os = "macos")]
        Command::Snapshot => {
            let snapshot = iwm::snapshot(cli.verbose > 0).map_err(|error| error.to_string())?;
            if snapshot.quartz_only {
                eprintln!(
                    "Quartz-only snapshot. For full details, allow access in System Settings > Privacy & Security > Accessibility, then run again."
                );
            }
            print_json(&snapshot)?;
        }
        #[cfg(not(target_os = "macos"))]
        Command::Snapshot => return Err("iwm snapshot requires macOS".into()),
        #[cfg(target_os = "macos")]
        Command::Move { x, y } => {
            let mut manager = iwm::Manager::default();
            manager.log_snapshot_timing = cli.verbose > 0;
            manager
                .move_focused_to(x, y)
                .map_err(|error| error.to_string())?;
        }
        #[cfg(not(target_os = "macos"))]
        Command::Move { x, y } => {
            let _ = (x, y);
            return Err("iwm move requires macOS".into());
        }
        Command::ConfigDefault => print_json(&iwm::config::Config::default())?,
        Command::ConfigSchema => print_json(&iwm::config::schema())?,
        Command::Add { a, b } => {
            let sum = add(a, b);
            match cli.format {
                Format::Text => println!("{}", sum.total),
                Format::Json => println!("{}", serde_json::to_string(&sum)?),
            }
        }
        Command::Push { dir: _, quiet: _ } => todo!(),
        Command::Completions { shell } => {
            clap_complete::generate(
                shell,
                &mut Cli::command(),
                env!("CARGO_BIN_NAME"),
                &mut io::stdout(),
            );
        }
    }
    Ok(())
}

fn print_json(value: &impl serde::Serialize) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, value)?;
    writeln!(stdout)
}
