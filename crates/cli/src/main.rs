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
        Command::Run => iwm::hotkeys::run_with_snapshot_timing(cli.verbose > 0)?,
        #[cfg(not(target_os = "macos"))]
        Command::Run => return Err("iwm run requires macOS".into()),
        Command::ConfigSchema => {
            let mut stdout = io::stdout().lock();
            serde_json::to_writer_pretty(&mut stdout, &iwm::config::schema())?;
            writeln!(stdout)?;
        }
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
