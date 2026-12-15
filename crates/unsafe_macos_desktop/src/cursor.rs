#[cfg(target_os = "macos")]
use objc2_core_foundation::CGPoint;
#[cfg(target_os = "macos")]
use objc2_core_graphics::{CGError, CGEvent, CGGetDisplaysWithPoint, CGWarpMouseCursorPosition};

use crate::Rect;

/// A saved pointer position or destination in global points.
/// The origin is the top left of the primary display. Positive y points down.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct Cursor {
    pub x: f64,
    pub y: f64,
}

impl Cursor {
    /// Tests whether the position lies inside `rect`, excluding its right and bottom edges.
    pub fn is_in(self, rect: &Rect) -> bool {
        rect.contains(self.x, self.y)
    }

    /// Returns a new position without moving the pointer.
    #[must_use]
    pub fn offset(self, dx: f64, dy: f64) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
        }
    }

    /// Returns the center if both dimensions are positive and the center is finite.
    pub fn center(rect: &Rect) -> Option<Self> {
        if rect.width <= 0.0 || rect.height <= 0.0 {
            return None;
        }
        let center = Self {
            x: rect.x + rect.width / 2.0,
            y: rect.y + rect.height / 2.0,
        };
        center.is_finite().then_some(center)
    }

    fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }
}

#[cfg(target_os = "macos")]
impl Cursor {
    /// Returns the pointer position, or `None` if Quartz cannot create an event.
    pub fn current() -> Option<Self> {
        let event = CGEvent::new(None)?;
        let point = CGEvent::location(Some(&event));
        Some(Self {
            x: point.x,
            y: point.y,
        })
    }

    /// Returns the display that contains this position, or `None` if the query fails or finds none.
    pub fn display(self) -> Option<u32> {
        if !self.is_finite() {
            return None;
        }
        let mut display = 0;
        let mut count = 0;
        // SAFETY: Both outputs are writable, and the limit matches the space for one display ID.
        let status = unsafe {
            CGGetDisplaysWithPoint(
                CGPoint::new(self.x, self.y),
                1,
                &raw mut display,
                &raw mut count,
            )
        };
        (status == CGError::Success && count == 1).then_some(display)
    }

    /// Moves the system pointer to this position without posting a mouse event.
    /// Quartz applies the display limits.
    ///
    /// # Errors
    /// Returns [`CursorError::InvalidPosition`] if either coordinate is not finite.
    /// Returns [`CursorError::Quartz`] if Core Graphics reports an error.
    ///
    /// # Examples
    /// ```no_run
    /// use macos_desktop::{Cursor, Rect};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let saved = Cursor::current().ok_or("cannot read the pointer position")?;
    /// let (x, y) = (100.0, 100.0);
    /// Cursor { x, y }.warp()?;
    ///
    /// let (dx, dy) = (10.0, 15.0);
    /// saved.offset(dx, dy).warp()?;
    ///
    /// let frame = Rect { x, y, width: 80.0, height: 60.0 };
    /// if let Some(target) = Cursor::center(&frame) {
    ///     target.warp()?;
    /// }
    /// saved.warp()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn warp(self) -> Result<(), CursorError> {
        if !self.is_finite() {
            return Err(CursorError::InvalidPosition);
        }
        let status = CGWarpMouseCursorPosition(CGPoint::new(self.x, self.y));
        if status == CGError::Success {
            Ok(())
        } else {
            Err(CursorError::Quartz(status.0))
        }
    }
}

#[cfg(target_os = "macos")]
#[derive(Debug, thiserror::Error)]
pub enum CursorError {
    #[error("cursor coordinates must be finite")]
    InvalidPosition,
    #[error("Core Graphics could not move the cursor: error {0}")]
    Quartz(i32),
}

#[cfg(test)]
mod tests {
    use super::Cursor;
    use crate::Rect;

    const FRAME: Rect = Rect {
        x: -100.0,
        y: -50.0,
        width: 99.0,
        height: 101.0,
    };

    #[test]
    fn offset_preserves_the_saved_center() {
        let saved = Cursor::center(&FRAME).unwrap();
        assert_eq!(saved.offset(52.0, -4.25), Cursor { x: 1.5, y: -3.75 });
        assert_eq!(saved, Cursor { x: -50.5, y: 0.5 });
    }

    #[test]
    fn frame_excludes_right_and_bottom_edges() {
        let top_left = Cursor {
            x: -100.0,
            y: -50.0,
        };
        assert!(top_left.is_in(&FRAME));
        assert!(!Cursor { x: -1.0, y: 0.0 }.is_in(&FRAME));
        assert!(!Cursor { x: -50.0, y: 51.0 }.is_in(&FRAME));
    }

    #[test]
    fn center_rejects_empty_or_nonfinite_geometry() {
        for rect in [
            Rect {
                width: 0.0,
                ..FRAME
            },
            Rect {
                height: -1.0,
                ..FRAME
            },
            Rect {
                width: f64::INFINITY,
                ..FRAME
            },
            Rect {
                x: f64::NAN,
                ..FRAME
            },
            Rect {
                x: f64::MAX,
                width: f64::MAX,
                ..FRAME
            },
        ] {
            assert_eq!(Cursor::center(&rect), None, "{rect:?}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_operations_reject_nonfinite_positions() {
        for point in [
            Cursor {
                x: f64::NAN,
                y: 0.0,
            },
            Cursor {
                x: 0.0,
                y: f64::INFINITY,
            },
        ] {
            assert_eq!(point.display(), None);
            assert!(matches!(
                point.warp(),
                Err(super::CursorError::InvalidPosition)
            ));
        }
    }

    // Keep the pointer still. The primary display must cover the first 200 points on both axes.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "moves the system pointer in an interactive macOS session"]
    fn warp_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        fn assert_near(actual: Cursor, expected: Cursor) {
            assert!(
                (actual.x - expected.x).abs() <= 1.0 && (actual.y - expected.y).abs() <= 1.0,
                "expected {expected:?} within one point, got {actual:?}"
            );
        }

        let read = || Cursor::current().ok_or("cannot read the pointer position");
        let frame = Rect {
            x: 100.0,
            y: 100.0,
            width: 80.0,
            height: 60.0,
        };
        let saved = read()?;
        let observations = (|| -> Result<_, Box<dyn std::error::Error>> {
            Cursor { x: 100.0, y: 100.0 }.warp()?;
            let absolute = read()?;
            absolute.offset(10.0, 15.0).warp()?;
            let relative = read()?;
            Cursor::center(&frame)
                .ok_or("missing frame center")?
                .warp()?;
            Ok([absolute, relative, read()?])
        })();

        saved.warp()?;
        assert_near(read()?, saved);
        let [absolute, relative, center] = observations?;
        assert_near(absolute, Cursor { x: 100.0, y: 100.0 });
        assert_near(relative, Cursor { x: 110.0, y: 115.0 });
        assert_near(center, Cursor { x: 140.0, y: 130.0 });
        let display = absolute
            .display()
            .ok_or("no display at the first position")?;
        assert_eq!(relative.display(), Some(display));
        assert_eq!(center.display(), Some(display));
        Ok(())
    }
}
