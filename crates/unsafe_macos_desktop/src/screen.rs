//! Map the window's display to its usable area in global Accessibility points.

use crate::Rect;

// AX counts down from the primary display's top. AppKit counts up from its bottom.
// The same transform converts in either direction.
pub(crate) fn flip_y(frame: Rect, primary_height: f64) -> Option<Rect> {
    let y = primary_height - frame.y - frame.height;
    (frame.x.is_finite()
        && y.is_finite()
        && frame.width.is_finite()
        && frame.width > 0.0
        && frame.height > 0.0)
        .then_some(Rect { y, ..frame })
}

// Compare full display frames, not usable areas. Keep the first (primary)
// display on ties or when the window is entirely off screen.
fn best_display<T>(window: Rect, screens: impl Iterator<Item = (T, Rect)>) -> Option<T> {
    let mut best = None;
    let mut largest = -1.0;
    for (screen, bounds) in screens {
        let width = (window.x + window.width).min(bounds.x + bounds.width) - window.x.max(bounds.x);
        let height =
            (window.y + window.height).min(bounds.y + bounds.height) - window.y.max(bounds.y);
        let area = width.max(0.0) * height.max(0.0);
        if area > largest {
            largest = area;
            best = Some(screen);
        }
    }
    best
}

#[cfg(target_os = "macos")]
pub(crate) fn usable_frame(window: Rect) -> Result<Rect, crate::WindowError> {
    use std::sync::mpsc;
    use std::time::Duration;

    use block2::RcBlock;
    use objc2::{MainThreadMarker, rc::autoreleasepool};
    use objc2_app_kit::NSScreen;
    use objc2_foundation::{NSOperationQueue, NSRect};

    use crate::WindowError;

    fn rect(r: NSRect) -> Rect {
        Rect {
            x: r.origin.x,
            y: r.origin.y,
            width: r.size.width,
            height: r.size.height,
        }
    }

    let lookup = move |mtm| {
        let screens = NSScreen::screens(mtm);
        let height = screens.firstObject()?.frame().size.height;
        let window = flip_y(window, height)?;
        let display = best_display(
            window,
            screens.iter().map(|s| {
                let bounds = rect(s.frame());
                (s, bounds)
            }),
        )?;
        flip_y(rect(display.visibleFrame()), height)
    };
    if let Some(mtm) = MainThreadMarker::new() {
        return lookup(mtm).ok_or(WindowError::NoDesktop);
    }

    // The hotkey worker cannot access NSScreen. Only send geometry across threads.
    let (tx, rx) = mpsc::sync_channel(1);
    let block = RcBlock::new(move || {
        let frame = autoreleasepool(|_| MainThreadMarker::new().and_then(lookup));
        let _ = tx.send(frame);
    });
    // SAFETY: The main queue copies the block, which owns its rectangle and sender.
    unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
    rx.recv_timeout(Duration::from_secs(1))
        .map_err(|_| WindowError::ScreenQueryTimeout)?
        .ok_or(WindowError::NoDesktop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maximize_uses_the_largest_overlap_and_preserves_dock_and_menu_insets() {
        let primary = Rect {
            x: 0.0,
            y: 0.0,
            width: 1440.0,
            height: 900.0,
        };
        let left = Rect {
            x: -1280.0,
            y: 180.0,
            width: 1280.0,
            height: 1024.0,
        };
        let usable = Rect {
            x: -1220.0,
            width: 1220.0,
            height: 1000.0,
            ..left
        };
        let window = Rect {
            x: -500.0,
            y: -100.0,
            width: 600.0,
            height: 400.0,
        };
        let screens = [(primary, primary), (usable, left)];
        let target = |frame| {
            let cocoa = flip_y(frame, primary.height)?;
            let visible = best_display(cocoa, screens.into_iter())?;
            flip_y(visible, primary.height)
        };
        let expected = Rect {
            y: -280.0,
            ..usable
        };
        assert_eq!(target(window), Some(expected));
        assert_eq!(target(expected), Some(expected));
    }

    #[test]
    fn offscreen_windows_return_to_the_primary_display() {
        let primary = Rect {
            width: 1200.0,
            height: 800.0,
            ..Rect::default()
        };
        let other = Rect {
            x: -1200.0,
            y: -800.0,
            ..primary
        };
        let window = Rect {
            x: 3000.0,
            y: 4000.0,
            ..primary
        };
        assert_eq!(
            best_display(window, [(1, primary), (2, other)].into_iter()),
            Some(1)
        );
        assert_eq!(best_display(window, std::iter::empty::<(u8, Rect)>()), None);
    }
}
