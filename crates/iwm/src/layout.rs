//! Tiling geometry and layout selection without desktop access.

use std::path::{Path, PathBuf};
use std::{fmt, fs, io, iter};

use macos_desktop::Rect;

/// How the tiled windows of a display share its usable area.
///
/// The focused window takes the first tile. One window always fills the area.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Layout {
    #[default]
    Fibonacci,
    Dwindle,
    Tall,
    Wide,
    Centered,
    Columns,
    Rows,
    Grid,
    /// Every tiled window fills the usable area. The focused window is in front.
    Monocle,
}

impl Layout {
    /// Every layout, in the order that `Selection::Next` visits them.
    pub const ALL: [Self; 9] = [
        Self::Fibonacci,
        Self::Dwindle,
        Self::Tall,
        Self::Wide,
        Self::Centered,
        Self::Columns,
        Self::Rows,
        Self::Grid,
        Self::Monocle,
    ];

    /// The name on the command line and in the state file.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Fibonacci => "fibonacci",
            Self::Dwindle => "dwindle",
            Self::Tall => "tall",
            Self::Wide => "wide",
            Self::Centered => "centered",
            Self::Columns => "columns",
            Self::Rows => "rows",
            Self::Grid => "grid",
            Self::Monocle => "monocle",
        }
    }

    /// ```
    /// use iwm::Layout;
    /// assert_eq!(Layout::from_name("grid"), Some(Layout::Grid));
    /// assert_eq!(Layout::from_name("Grid"), None);
    /// ```
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|layout| layout.name() == name)
    }

    /// Split `area` into `count` tiles. Layouts with a first tile of a different
    /// size give it `ratio` of the area.
    pub fn tiles(self, area: Rect, count: usize, ratio: f64) -> Vec<Rect> {
        match self {
            Self::Fibonacci => fibonacci(area, count, ratio),
            Self::Dwindle => dwindle(area, count, ratio),
            Self::Tall => tall(area, count, ratio),
            Self::Wide => wide(area, count, ratio),
            Self::Centered => centered(area, count, ratio),
            Self::Columns => columns(area, count),
            Self::Rows => rows(area, count),
            Self::Grid => grid(area, count),
            Self::Monocle => vec![area; count],
        }
    }
}

impl fmt::Display for Layout {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Which layout to apply, given the last one applied.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Selection {
    Set(Layout),
    /// The layout after the current one in `Layout::ALL`. Wraps around.
    Next,
    Previous,
    /// Any layout except the current one.
    Random,
}

impl Selection {
    /// `seed` only matters for `Random`. Each seed selects one of the other layouts.
    ///
    /// ```
    /// use iwm::{Layout, layout::Selection};
    /// assert_eq!(Selection::Next.resolve(Layout::Monocle, 0), Layout::Fibonacci);
    /// assert_ne!(Selection::Random.resolve(Layout::Tall, 7), Layout::Tall);
    /// ```
    pub fn resolve(self, current: Layout, seed: usize) -> Layout {
        let all = Layout::ALL;
        let at = all
            .iter()
            .position(|&layout| layout == current)
            .unwrap_or(0);
        let step = match self {
            Self::Set(layout) => return layout,
            Self::Next => 1,
            Self::Previous => all.len() - 1,
            Self::Random => 1 + seed % (all.len() - 1),
        };
        all[(at + step) % all.len()]
    }
}

/// A number that differs between processes, for `Selection::resolve`.
pub fn random_seed() -> usize {
    use std::hash::{BuildHasher, RandomState};

    #[expect(
        clippy::cast_possible_truncation,
        reason = "any part of the hash serves as a seed"
    )]
    let seed = RandomState::new().hash_one(0) as usize;
    seed
}

/// The file that holds the name of the last applied layout:
/// `$XDG_STATE_HOME/iwm/layout`, or `~/.local/state/iwm/layout`.
/// `None` if neither directory is known.
pub fn state_path() -> Option<PathBuf> {
    let state = std::env::var_os("XDG_STATE_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(std::env::home_dir()?.join(".local/state")))?;
    Some(state.join("iwm/layout"))
}

/// Read the last applied layout. A missing or unreadable file gives the default.
pub fn load(path: &Path) -> Layout {
    fs::read_to_string(path)
        .ok()
        .and_then(|name| Layout::from_name(name.trim()))
        .unwrap_or_default()
}

/// Record the applied layout, creating the directory if needed.
///
/// # Errors
/// Returns an error if the directory or the file cannot be written.
pub fn save(path: &Path, layout: Layout) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    fs::write(path, format!("{layout}\n"))
}

/// Resolve `selection` against the layout recorded in `state` and record the result.
///
/// The layout is valid even if it could not be recorded, so the write result
/// is returned beside it. Without a state file, the current layout is the default.
pub fn select(selection: Selection, state: Option<&Path>) -> (Layout, io::Result<()>) {
    let current = state.map_or_else(Layout::default, load);
    let layout = selection.resolve(current, random_seed());
    (layout, state.map_or(Ok(()), |path| save(path, layout)))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "window counts are far below 2^52"
)]
fn float(count: usize) -> f64 {
    count as f64
}

/// The left `width` of `area` and the rest.
fn cut_left(area: Rect, width: f64) -> (Rect, Rect) {
    (
        Rect { width, ..area },
        Rect {
            x: area.x + width,
            width: area.width - width,
            ..area
        },
    )
}

/// The top `height` of `area` and the rest.
fn cut_top(area: Rect, height: f64) -> (Rect, Rect) {
    (
        Rect { height, ..area },
        Rect {
            y: area.y + height,
            height: area.height - height,
            ..area
        },
    )
}

/// Cut `area` into `count` equal parts, side by side or stacked from the top.
fn split(area: Rect, count: usize, side_by_side: bool) -> impl Iterator<Item = Rect> {
    let width = area.width / float(count);
    let height = area.height / float(count);
    (0..count).map(move |index| {
        if side_by_side {
            Rect {
                x: area.x + width * float(index),
                width,
                ..area
            }
        } else {
            Rect {
                y: area.y + height * float(index),
                height,
                ..area
            }
        }
    })
}

/// Split `area` into `count` tiles that spiral clockwise toward the last tile.
///
/// Each tile takes `ratio` of the remaining space on the left, top, right and
/// bottom in turn. The last tile takes the rest, so one tile fills the area.
///
/// ```
/// use iwm::{Rect, layout::fibonacci};
/// let area = Rect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 };
/// let tiles = fibonacci(area, 4, 0.5);
/// assert_eq!(tiles[0], Rect { x: 0.0, y: 0.0, width: 500.0, height: 800.0 });
/// assert_eq!(tiles[1], Rect { x: 500.0, y: 0.0, width: 500.0, height: 400.0 });
/// assert_eq!(tiles[2], Rect { x: 750.0, y: 400.0, width: 250.0, height: 400.0 });
/// assert_eq!(tiles[3], Rect { x: 500.0, y: 400.0, width: 250.0, height: 400.0 });
/// ```
pub fn fibonacci(area: Rect, count: usize, ratio: f64) -> Vec<Rect> {
    let mut rest = area;
    (0..count)
        .map(|index| {
            if index + 1 == count {
                return rest;
            }
            let width = rest.width * ratio;
            let height = rest.height * ratio;
            let (tile, remainder) = match index % 4 {
                0 => cut_left(rest, width),
                1 => cut_top(rest, height),
                2 => (
                    Rect {
                        x: rest.x + rest.width - width,
                        width,
                        ..rest
                    },
                    Rect {
                        width: rest.width - width,
                        ..rest
                    },
                ),
                _ => (
                    Rect {
                        y: rest.y + rest.height - height,
                        height,
                        ..rest
                    },
                    Rect {
                        height: rest.height - height,
                        ..rest
                    },
                ),
            };
            rest = remainder;
            tile
        })
        .collect()
}

/// Split `area` into `count` tiles that shrink toward the bottom right corner.
///
/// Each tile takes `ratio` of the remaining space on the left, then on the top,
/// in turn. The last tile takes the rest.
///
/// ```
/// use iwm::{Rect, layout::dwindle};
/// let area = Rect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 };
/// let tiles = dwindle(area, 4, 0.5);
/// assert_eq!(tiles[1], Rect { x: 500.0, y: 0.0, width: 500.0, height: 400.0 });
/// assert_eq!(tiles[2], Rect { x: 500.0, y: 400.0, width: 250.0, height: 400.0 });
/// assert_eq!(tiles[3], Rect { x: 750.0, y: 400.0, width: 250.0, height: 400.0 });
/// ```
pub fn dwindle(area: Rect, count: usize, ratio: f64) -> Vec<Rect> {
    let mut rest = area;
    (0..count)
        .map(|index| {
            if index + 1 == count {
                return rest;
            }
            let (tile, remainder) = if index % 2 == 0 {
                cut_left(rest, rest.width * ratio)
            } else {
                cut_top(rest, rest.height * ratio)
            };
            rest = remainder;
            tile
        })
        .collect()
}

/// Give the first tile `ratio` of the width on the left. Stack the others in
/// equal rows on the right.
///
/// ```
/// use iwm::{Rect, layout::tall};
/// let area = Rect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 };
/// let tiles = tall(area, 3, 0.6);
/// assert_eq!(tiles[0], Rect { x: 0.0, y: 0.0, width: 600.0, height: 800.0 });
/// assert_eq!(tiles[1], Rect { x: 600.0, y: 0.0, width: 400.0, height: 400.0 });
/// assert_eq!(tiles[2], Rect { x: 600.0, y: 400.0, width: 400.0, height: 400.0 });
/// ```
pub fn tall(area: Rect, count: usize, ratio: f64) -> Vec<Rect> {
    if count < 2 {
        return vec![area; count];
    }
    let (first, stack) = cut_left(area, area.width * ratio);
    iter::once(first)
        .chain(split(stack, count - 1, false))
        .collect()
}

/// Give the first tile `ratio` of the height on the top. Put the others in
/// equal columns below.
///
/// ```
/// use iwm::{Rect, layout::wide};
/// let area = Rect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 };
/// let tiles = wide(area, 3, 0.5);
/// assert_eq!(tiles[0], Rect { x: 0.0, y: 0.0, width: 1000.0, height: 400.0 });
/// assert_eq!(tiles[1], Rect { x: 0.0, y: 400.0, width: 500.0, height: 400.0 });
/// assert_eq!(tiles[2], Rect { x: 500.0, y: 400.0, width: 500.0, height: 400.0 });
/// ```
pub fn wide(area: Rect, count: usize, ratio: f64) -> Vec<Rect> {
    if count < 2 {
        return vec![area; count];
    }
    let (first, row) = cut_top(area, area.height * ratio);
    iter::once(first)
        .chain(split(row, count - 1, true))
        .collect()
}

/// Give the first tile `ratio` of the width in the center. The others go to
/// the right and the left in turn, in equal rows on each side.
///
/// Two tiles have no use for a center, so they use [`tall`].
///
/// ```
/// use iwm::{Rect, layout::centered};
/// let area = Rect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 };
/// let tiles = centered(area, 4, 0.5);
/// assert_eq!(tiles[0], Rect { x: 250.0, y: 0.0, width: 500.0, height: 800.0 });
/// assert_eq!(tiles[1], Rect { x: 750.0, y: 0.0, width: 250.0, height: 400.0 });
/// assert_eq!(tiles[2], Rect { x: 0.0, y: 0.0, width: 250.0, height: 800.0 });
/// assert_eq!(tiles[3], Rect { x: 750.0, y: 400.0, width: 250.0, height: 400.0 });
/// ```
pub fn centered(area: Rect, count: usize, ratio: f64) -> Vec<Rect> {
    if count < 3 {
        return tall(area, count, ratio);
    }
    let width = area.width * ratio;
    let (left, rest) = cut_left(area, (area.width - width) / 2.0);
    let (first, right) = cut_left(rest, width);
    let others = count - 1;
    let mut right = split(right, others.div_ceil(2), false);
    let mut left = split(left, others / 2, false);
    iter::once(first)
        .chain((0..others).filter_map(|index| {
            if index % 2 == 0 {
                right.next()
            } else {
                left.next()
            }
        }))
        .collect()
}

/// Split `area` into `count` columns of equal width, from the left.
///
/// ```
/// use iwm::{Rect, layout::columns};
/// let area = Rect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 };
/// assert_eq!(columns(area, 4)[3], Rect { x: 750.0, y: 0.0, width: 250.0, height: 800.0 });
/// ```
pub fn columns(area: Rect, count: usize) -> Vec<Rect> {
    split(area, count, true).collect()
}

/// Split `area` into `count` rows of equal height, from the top.
///
/// ```
/// use iwm::{Rect, layout::rows};
/// let area = Rect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 };
/// assert_eq!(rows(area, 2)[1], Rect { x: 0.0, y: 400.0, width: 1000.0, height: 400.0 });
/// ```
pub fn rows(area: Rect, count: usize) -> Vec<Rect> {
    split(area, count, false).collect()
}

/// Split `area` into rows of equal height with the same number of tiles in each.
///
/// The grid has as many columns as the smallest square that holds `count`
/// tiles. The tiles of a last row that is not full are wider and fill the row.
///
/// ```
/// use iwm::{Rect, layout::grid};
/// let area = Rect { x: 0.0, y: 0.0, width: 1000.0, height: 800.0 };
/// let tiles = grid(area, 3);
/// assert_eq!(tiles[0], Rect { x: 0.0, y: 0.0, width: 500.0, height: 400.0 });
/// assert_eq!(tiles[1], Rect { x: 500.0, y: 0.0, width: 500.0, height: 400.0 });
/// assert_eq!(tiles[2], Rect { x: 0.0, y: 400.0, width: 1000.0, height: 400.0 });
/// ```
pub fn grid(area: Rect, count: usize) -> Vec<Rect> {
    let Some(columns) = (1..=count).find(|columns| columns * columns >= count) else {
        return Vec::new();
    };
    let rows = count.div_ceil(columns);
    split(area, rows, false)
        .enumerate()
        .flat_map(|(row, strip)| {
            let tiles = if row + 1 == rows {
                count - columns * row
            } else {
                columns
            };
            split(strip, tiles, true)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        x: -1280.0,
        y: 25.0,
        width: 1280.0,
        height: 960.0,
    };

    #[test]
    fn no_windows_need_no_tiles_and_one_window_fills_the_area() {
        for layout in Layout::ALL {
            assert!(layout.tiles(AREA, 0, 0.5).is_empty(), "{layout}");
            assert_eq!(layout.tiles(AREA, 1, 0.5), [AREA], "{layout}");
        }
    }

    #[test]
    fn tiles_cover_the_area_without_overlap() {
        let tiling = Layout::ALL
            .into_iter()
            .filter(|&layout| layout != Layout::Monocle);
        for (layout, count) in tiling.flat_map(|layout| (2..=7).map(move |count| (layout, count))) {
            let tiles = layout.tiles(AREA, count, 0.6);
            assert_eq!(tiles.len(), count, "{layout}");
            let covered: f64 = tiles.iter().map(|tile| tile.width * tile.height).sum();
            assert!(
                (covered - AREA.width * AREA.height).abs() < 1e-6,
                "{layout} {count}"
            );
            for (index, a) in tiles.iter().enumerate() {
                assert!(a.x >= AREA.x - 1e-9 && a.x + a.width <= AREA.x + AREA.width + 1e-9);
                assert!(a.y >= AREA.y - 1e-9 && a.y + a.height <= AREA.y + AREA.height + 1e-9);
                for b in &tiles[index + 1..] {
                    let width = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
                    let height = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
                    assert!(
                        width < 1e-9 || height < 1e-9,
                        "{layout}: {a:?} overlaps {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_fifth_tile_starts_a_new_turn_on_the_left() {
        let tiles = fibonacci(AREA, 6, 0.5);
        let fifth = Rect {
            x: -640.0,
            y: 505.0,
            width: 160.0,
            height: 240.0,
        };
        assert_eq!(tiles[4..], [fifth, Rect { x: -480.0, ..fifth }]);
    }

    #[test]
    fn monocle_gives_every_window_the_whole_area() {
        assert_eq!(Layout::Monocle.tiles(AREA, 3, 0.5), [AREA; 3]);
    }

    #[test]
    fn names_are_distinct_and_parse_back() {
        for layout in Layout::ALL {
            assert_eq!(Layout::from_name(&layout.to_string()), Some(layout));
        }
        assert_eq!(Layout::from_name("spiral"), None);
    }

    #[test]
    fn next_and_previous_visit_every_layout_and_wrap() {
        let count = Layout::ALL.len();
        let mut layout = Layout::default();
        for expected in Layout::ALL.into_iter().cycle().skip(1).take(count) {
            assert_eq!(Selection::Previous.resolve(expected, 0), layout);
            layout = Selection::Next.resolve(layout, 0);
            assert_eq!(layout, expected);
        }
        assert_eq!(layout, Layout::default());
        assert_eq!(
            Selection::Set(Layout::Grid).resolve(layout, 0),
            Layout::Grid
        );
    }

    #[test]
    fn random_reaches_every_other_layout_and_never_the_current_one() {
        let others = Layout::ALL.len() - 1;
        for (index, current) in Layout::ALL.into_iter().enumerate() {
            let reached: Vec<_> = (0..others)
                .map(|seed| Selection::Random.resolve(current, seed))
                .collect();
            let expected: Vec<_> = Layout::ALL
                .into_iter()
                .cycle()
                .skip(index + 1)
                .take(others)
                .collect();
            assert_eq!(reached, expected);
            assert!((0..100).all(|seed| Selection::Random.resolve(current, seed) != current));
        }
    }

    #[test]
    fn selection_continues_from_the_recorded_layout() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("iwm/layout");
        let select = |selection| {
            let (layout, saved) = select(selection, Some(&path));
            saved.unwrap();
            layout
        };

        assert_eq!(select(Selection::Next), Layout::Dwindle);
        assert_eq!(select(Selection::Next), Layout::Tall);
        assert_eq!(select(Selection::Set(Layout::Fibonacci)), Layout::Fibonacci);
        assert_eq!(select(Selection::Previous), Layout::Monocle);
        assert_eq!(fs::read_to_string(&path).unwrap(), "monocle\n");
        assert_ne!(select(Selection::Random), Layout::Monocle);

        fs::write(&path, "spiral").unwrap();
        assert_eq!(load(&path), Layout::Fibonacci);
    }

    #[test]
    fn a_layout_that_cannot_be_recorded_is_still_selected() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("file");
        fs::write(&file, "").unwrap();
        let (layout, saved) = select(Selection::Set(Layout::Grid), Some(&file.join("layout")));
        assert_eq!(layout, Layout::Grid);
        assert!(saved.is_err());
        assert_eq!(select(Selection::Next, None).0, Layout::Dwindle);
    }
}
