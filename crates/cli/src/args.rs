//! Command line definition.
//!
//! Boilerplate example: use the shape, keep the completions, overhaul for
//! correctness in the application.

use std::path::PathBuf;

use clap::{ArgAction, Parser, Subcommand, ValueEnum};
use clap_complete::Shell;

/// Environment variable that supplies `--token` when the flag is absent.
const TOKEN_ENV: &str = "IWM_TOKEN";

#[derive(Debug, Parser)]
#[command(version, about, arg_required_else_help = true)]
pub(crate) struct Cli {
    /// Example boolean flag shared by all subcommands
    #[arg(short = 'C', long = "git-dir", global = true)]
    pub(crate) git_dir: bool,

    /// Print snapshot timings to stderr
    #[arg(short, long, action = ArgAction::Count, global = true)]
    pub(crate) verbose: u8,

    /// API token, falls back to the environment when the flag is absent
    #[arg(long, env = TOKEN_ENV, hide_env_values = true, global = true)]
    pub(crate) token: Option<String>,

    /// Output format for the add command
    #[arg(long, value_enum, default_value_t = Format::Text, global = true)]
    pub(crate) format: Format,

    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Format {
    Text,
    Json,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Run the macOS window manager with the default hotkeys
    Run,
    /// Print a snapshot of macOS applications and windows as JSON
    ///
    /// Without Accessibility access, macOS can prompt for approval. The command
    /// prints read-only Quartz metadata until access is granted.
    Snapshot,
    /// Move the focused window's top-left corner to absolute screen coordinates in points
    ///
    /// The origin is the primary display's top-left corner.
    /// The command moves the window that has focus at snapshot time, usually Terminal.
    Move {
        /// Horizontal position in points, positive to the right
        #[arg(allow_negative_numbers = true, value_parser = parse_coordinate)]
        x: f64,
        /// Vertical position in points, positive down
        #[arg(allow_negative_numbers = true, value_parser = parse_coordinate)]
        y: f64,
    },
    /// Print the default iwm configuration as JSON
    ConfigDefault,
    /// Print the JSON Schema for the iwm configuration
    ConfigSchema,
    /// Add two numbers
    Add {
        /// First number
        a: u64,
        /// Second number
        b: u64,
    },
    /// Push to a remote
    Push {
        /// Directory to push
        dir: PathBuf,

        /// Suppress output
        #[arg(short, long)]
        quiet: bool,
    },
    /// Print shell completions to stdout
    #[command(hide = true)]
    Completions {
        /// Shell to generate completions for
        shell: Shell,
    },
}

fn parse_coordinate(input: &str) -> Result<f64, String> {
    input
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or_else(|| "expected a finite coordinate".into())
}

#[cfg(test)]
mod tests {
    use clap::{CommandFactory, Parser};

    use super::{Cli, Command};

    #[test]
    fn move_accepts_signed_fractional_coordinates() {
        let cli = Cli::try_parse_from(["iwm", "move", "-12.5", "-30.25"]).unwrap();
        let Command::Move { x, y } = cli.command else {
            panic!("expected move");
        };
        assert_eq!((x, y), (-12.5, -30.25));
    }

    #[test]
    fn verify_cli() {
        Cli::command().debug_assert();
    }
}
