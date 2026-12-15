//! Tiling geometry without desktop access.

use macos_desktop::Rect;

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
                0 => (
                    Rect { width, ..rest },
                    Rect {
                        x: rest.x + width,
                        width: rest.width - width,
                        ..rest
                    },
                ),
                1 => (
                    Rect { height, ..rest },
                    Rect {
                        y: rest.y + height,
                        height: rest.height - height,
                        ..rest
                    },
                ),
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
        assert!(fibonacci(AREA, 0, 0.5).is_empty());
        assert_eq!(fibonacci(AREA, 1, 0.5), [AREA]);
    }

    #[test]
    fn tiles_cover_the_area_without_overlap() {
        let tiles = fibonacci(AREA, 6, 0.6);
        let covered: f64 = tiles.iter().map(|tile| tile.width * tile.height).sum();
        assert!((covered - AREA.width * AREA.height).abs() < 1e-6);
        for (index, a) in tiles.iter().enumerate() {
            assert!(a.x >= AREA.x && a.x + a.width <= AREA.x + AREA.width + 1e-9);
            assert!(a.y >= AREA.y && a.y + a.height <= AREA.y + AREA.height + 1e-9);
            for b in &tiles[index + 1..] {
                let width = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
                let height = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
                assert!(width < 1e-9 || height < 1e-9, "{a:?} overlaps {b:?}");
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
}
