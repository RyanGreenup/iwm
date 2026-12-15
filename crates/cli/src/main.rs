//! Command line entry point for `iwm`.

mod args;

use std::error::Error;
use std::io::{self, Write};
use std::process::ExitCode;

use clap::{CommandFactory, Parser};
use iwm::config::BINDINGS;
use iwm::hotkeys::Command as WindowCommand;
use iwm::{Action, Shortcut};
use serde::Serializer;

use crate::args::{Cli, Command, Config};

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<(), Box<dyn Error>> {
    match cli.command {
        #[cfg(target_os = "macos")]
        Command::Run => iwm::hotkeys::run_with_snapshot_timing(cli.verbose)?,
        #[cfg(not(target_os = "macos"))]
        Command::Run => return Err("iwm run requires macOS".into()),
        #[cfg(target_os = "macos")]
        Command::Snapshot => {
            let snapshot = iwm::snapshot(cli.verbose)?;
            if snapshot.quartz_only {
                eprintln!(
                    "Quartz-only snapshot. For full details, allow access in System Settings > Privacy & Security > Accessibility, then run again."
                );
            }
            print_json(&snapshot)?;
        }
        #[cfg(not(target_os = "macos"))]
        Command::Snapshot => return Err("iwm snapshot requires macOS".into()),
        Command::Move {
            direction: Some(direction),
            x: None,
            y: None,
        } => execute(direction.into(), cli.verbose)?,
        Command::Move {
            x: Some(x),
            y: Some(y),
            direction: None,
        } => {
            #[cfg(target_os = "macos")]
            manager(cli.verbose).move_focused_to(x, y)?;
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (x, y);
                return Err("iwm move requires macOS".into());
            }
        }
        Command::Move { .. } => Cli::command()
            .error(
                clap::error::ErrorKind::ArgumentConflict,
                "use a direction or X Y, not both",
            )
            .exit(),
        Command::Resize { direction, large } => execute(direction.resize(large), cli.verbose)?,
        #[cfg(target_os = "macos")]
        Command::Minimize => manager(cli.verbose).minimize_focused()?,
        #[cfg(not(target_os = "macos"))]
        Command::Minimize => return Err("iwm minimize requires macOS".into()),
        #[cfg(target_os = "macos")]
        Command::Maximize => manager(cli.verbose).maximize_focused()?,
        #[cfg(not(target_os = "macos"))]
        Command::Maximize => return Err("iwm maximize requires macOS".into()),
        #[cfg(target_os = "macos")]
        Command::Layout { layout } => {
            let mut manager = manager(cli.verbose);
            manager.active_workspace.layout = layout.into();
            manager.apply_layout()?;
        }
        #[cfg(not(target_os = "macos"))]
        Command::Layout { .. } => return Err("iwm layout requires macOS".into()),
        Command::Bindings { json: true } => print_json(BINDINGS)?,
        Command::Bindings { json: false } => print_bindings(io::stdout().lock())?,
        Command::Simulate { frame, keys } => {
            let mut stdout = io::stdout().lock();
            serde_json::Serializer::pretty(&mut stdout).collect_seq(iwm::simulate(frame, &keys))?;
            writeln!(stdout)?;
        }
        Command::Config(Config::Default) => print_json(&iwm::config::Config::default())?,
        Command::Config(Config::Schema) => print_json(&iwm::config::schema())?,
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

#[cfg(target_os = "macos")]
fn manager(verbose: bool) -> iwm::Manager {
    let mut manager = iwm::Manager::default();
    manager.log_snapshot_timing = verbose;
    manager
}

#[cfg(target_os = "macos")]
fn execute(command: WindowCommand, verbose: bool) -> Result<(), Box<dyn Error>> {
    manager(verbose).execute(command)?;
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn execute(command: WindowCommand, _: bool) -> Result<(), Box<dyn Error>> {
    use WindowCommand::{MoveDown, MoveLeft, MoveRight, MoveUp};
    match command {
        MoveLeft | MoveDown | MoveUp | MoveRight => Err("iwm move requires macOS".into()),
        _ => Err("iwm resize requires macOS".into()),
    }
}

fn print_bindings(mut out: impl Write) -> io::Result<()> {
    writeln!(out, "MODE\t{:<20} {:<8} ACTION", "KEY", "REPEAT")?;
    for binding in BINDINGS {
        let shortcut = Shortcut {
            key: binding.key,
            modifiers: binding.modifiers,
        };
        let repeat = if binding.repeat { "yes" } else { "no" };
        write!(out, "{:?}\t{shortcut:<20} {repeat:<8} ", binding.mode)?;
        match binding.action {
            Action::SetMode(mode) => writeln!(out, "enter {mode:?}"),
            Action::Press(key) => writeln!(out, "press {key:?}"),
            Action::Send(command) => writeln!(out, "{}", invocation(command)),
        }?;
    }
    Ok(())
}

fn invocation(command: WindowCommand) -> &'static str {
    match command {
        WindowCommand::MoveLeft => "iwm move left",
        WindowCommand::MoveDown => "iwm move down",
        WindowCommand::MoveUp => "iwm move up",
        WindowCommand::MoveRight => "iwm move right",
        WindowCommand::ResizeLeft => "iwm resize left",
        WindowCommand::ResizeLeftLarge => "iwm resize left --large",
        WindowCommand::ResizeRight => "iwm resize right",
        WindowCommand::ResizeRightLarge => "iwm resize right --large",
    }
}

fn print_json(value: &(impl serde::Serialize + ?Sized)) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer_pretty(&mut stdout, value)?;
    writeln!(stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_window_invocation_selects_the_bound_command() {
        for binding in BINDINGS {
            let Action::Send(expected) = binding.action else {
                continue;
            };
            let cli = Cli::try_parse_from(invocation(expected).split_whitespace()).unwrap();
            let actual = match cli.command {
                Command::Move {
                    direction: Some(direction),
                    ..
                } => direction.into(),
                Command::Resize { direction, large } => direction.resize(large),
                other => panic!("unexpected command: {other:?}"),
            };
            assert_eq!(actual, expected);
        }
    }
}
