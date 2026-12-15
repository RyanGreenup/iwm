//! Argument grammar for the window manager and the offline shortcut harness.

use clap::{Parser, Subcommand, ValueEnum};
use clap_complete::Shell;
use iwm::hotkeys::Command as WindowCommand;
use iwm::layout::Selection;
use iwm::{Rect, Shortcut};

/// Control focused macOS windows or inspect shortcuts without a desktop.
#[derive(Debug, Parser)]
#[command(name = "iwm", version, arg_required_else_help = true)]
pub(crate) struct Cli {
    /// Print snapshot timings to stderr
    #[arg(short, long, global = true, overrides_with = "verbose")]
    pub(crate) verbose: bool,

    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Run the default keyboard shortcuts on macOS
    Run,
    /// Print a macOS desktop snapshot as JSON
    ///
    /// Without Accessibility access, macOS can prompt for approval. The command
    /// prints read-only Quartz metadata until access is granted.
    Snapshot,
    /// Move the focused window by one step or set its top-left position in points
    ///
    /// A step is a quarter of the window width or height, with a 40-point minimum.
    /// Absolute coordinates start at the primary display's top-left corner.
    /// The command targets the window with focus at snapshot time, usually Terminal.
    #[command(
        subcommand_negates_reqs = true,
        override_usage = "iwm move [OPTIONS] <DIRECTION>\n       iwm move [OPTIONS] <X> <Y>"
    )]
    Move {
        #[command(subcommand)]
        direction: Option<Direction>,
        /// Horizontal position in points, positive to the right
        #[arg(required = true, allow_negative_numbers = true, value_parser = parse_coordinate)]
        x: Option<f64>,
        /// Vertical position in points, positive down
        #[arg(required = true, allow_negative_numbers = true, value_parser = parse_coordinate)]
        y: Option<f64>,
    },
    /// Shrink (left) or widen (right) the focused window by 20 points
    Resize {
        direction: Horizontal,
        /// Animate a quarter-width step of at least 40 points instead
        #[arg(long)]
        large: bool,
    },
    /// Minimize the focused window to the Dock
    Minimize,
    /// Fill the usable area of the focused window's display without entering full screen
    Maximize,
    /// Tile every visible standard window that can move and resize
    ///
    /// Each window stays on its display and fills part of the usable area.
    /// The focused window takes the first tile. The command prints the name of
    /// the layout and records it, so `next`, `previous` and `random` continue
    /// from the last layout applied.
    Layout { layout: Layout },
    /// List default shortcuts by mode, including mode switches and key presses
    Bindings {
        /// Print the binding records as JSON
        #[arg(long)]
        json: bool,
    },
    /// Replay shortcuts offline and print the action, mode and frame after each key as JSON
    ///
    /// Start in Normal mode. Each argument is a separate press and release.
    /// Example: iwm simulate ctrl+option+m h escape cmd+r shift+l
    Simulate {
        /// Initial window in points. No desktop access or keyboard events.
        #[arg(long, value_name = "X,Y,WIDTH,HEIGHT", allow_hyphen_values = true, default_value = "0,0,800,600", value_parser = parse_frame)]
        frame: Rect,
        #[arg(required = true, value_name = "KEY")]
        keys: Vec<Shortcut>,
    },
    /// Print the default configuration or its JSON Schema
    #[command(subcommand)]
    Config(Config),
    /// Generate shell completions
    Completions { shell: Shell },
}

#[derive(Debug, Subcommand)]
pub(crate) enum Config {
    /// Print the default configuration as JSON
    Default,
    /// Print the JSON Schema for the configuration
    Schema,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Direction {
    /// Move left by a quarter of the window width
    Left,
    /// Move down by a quarter of the window height
    Down,
    /// Move up by a quarter of the window height
    Up,
    /// Move right by a quarter of the window width
    Right,
}

impl From<Direction> for WindowCommand {
    fn from(direction: Direction) -> Self {
        match direction {
            Direction::Left => Self::MoveLeft,
            Direction::Down => Self::MoveDown,
            Direction::Up => Self::MoveUp,
            Direction::Right => Self::MoveRight,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Horizontal {
    Left,
    Right,
}

impl Horizontal {
    pub(crate) fn resize(self, large: bool) -> WindowCommand {
        match (self, large) {
            (Self::Left, false) => WindowCommand::ResizeLeft,
            (Self::Right, false) => WindowCommand::ResizeRight,
            (Self::Left, true) => WindowCommand::ResizeLeftLarge,
            (Self::Right, true) => WindowCommand::ResizeRightLarge,
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Layout {
    /// Halve the remaining space for each window, clockwise from the left
    Fibonacci,
    /// Halve the remaining space for each window, toward the bottom right
    Dwindle,
    /// Focused window on the left, the others in rows on the right
    Tall,
    /// Focused window on top, the others in columns below
    Wide,
    /// Focused window in the center, the others in rows on both sides
    Centered,
    /// Columns of equal width
    Columns,
    /// Rows of equal height
    Rows,
    /// Rows and columns of equal size
    Grid,
    /// Every window fills the display
    Monocle,
    /// The layout after the last one applied, in the order above
    Next,
    /// The layout before the last one applied
    Previous,
    /// Any layout except the last one applied
    Random,
}

impl From<Layout> for Selection {
    fn from(layout: Layout) -> Self {
        Self::Set(match layout {
            Layout::Fibonacci => iwm::Layout::Fibonacci,
            Layout::Dwindle => iwm::Layout::Dwindle,
            Layout::Tall => iwm::Layout::Tall,
            Layout::Wide => iwm::Layout::Wide,
            Layout::Centered => iwm::Layout::Centered,
            Layout::Columns => iwm::Layout::Columns,
            Layout::Rows => iwm::Layout::Rows,
            Layout::Grid => iwm::Layout::Grid,
            Layout::Monocle => iwm::Layout::Monocle,
            Layout::Next => return Self::Next,
            Layout::Previous => return Self::Previous,
            Layout::Random => return Self::Random,
        })
    }
}

fn parse_coordinate(input: &str) -> Result<f64, &'static str> {
    input
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
        .ok_or("expected a finite coordinate")
}

fn parse_frame(input: &str) -> Result<Rect, &'static str> {
    let mut values = input.split(',');
    let mut next = || parse_coordinate(values.next().ok_or("expected X,Y,WIDTH,HEIGHT")?);
    let frame = Rect {
        x: next()?,
        y: next()?,
        width: next()?,
        height: next()?,
    };
    if values.next().is_some() {
        return Err("expected X,Y,WIDTH,HEIGHT");
    }
    if frame.width <= 0.0 || frame.height <= 0.0 {
        return Err("width and height must be positive");
    }
    Ok(frame)
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn move_accepts_signed_fractional_coordinates() {
        let cli = Cli::try_parse_from(["iwm", "move", "-12.5", "-30.25"]).unwrap();
        let Command::Move {
            direction: None,
            x,
            y,
        } = cli.command
        else {
            panic!("expected absolute move");
        };
        assert_eq!((x, y), (Some(-12.5), Some(-30.25)));
    }

    #[test]
    fn verbosity_can_precede_a_move_direction() {
        let cli = Cli::try_parse_from(["iwm", "move", "-v", "left"]).unwrap();
        assert!(cli.verbose);
        assert!(matches!(
            cli.command,
            Command::Move {
                direction: Some(Direction::Left),
                x: None,
                y: None
            }
        ));
    }

    #[test]
    fn every_library_layout_has_a_layout_argument_of_the_same_name() {
        for expected in iwm::Layout::ALL {
            let cli = Cli::try_parse_from(["iwm", "layout", expected.name()]).unwrap();
            let Command::Layout { layout } = cli.command else {
                panic!("expected layout");
            };
            assert_eq!(Selection::from(layout), Selection::Set(expected));
        }
    }

    #[test]
    fn verify_cli() {
        Cli::command().debug_assert();
    }
}
