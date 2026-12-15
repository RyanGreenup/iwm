//! A click-through outline. Never move or resize the focused window.

use std::time::Duration;

use crate::{FocusPulse, Rect};

const DURATION: Duration = Duration::from_millis(400);

// Probe live focus only when feedback is enabled. An unavailable probe cannot
// establish a change and must not prevent activation.
pub(crate) fn should_show(pulse: FocusPulse, was_focused: impl FnOnce() -> Option<bool>) -> bool {
    pulse == FocusPulse::On && was_focused() == Some(false)
}

// AX counts down from the primary screen's top. AppKit counts up from its bottom.
fn panel_frame(frame: Rect, primary_height: f64) -> Option<Rect> {
    let y = primary_height - frame.y - frame.height;
    (frame.x.is_finite()
        && y.is_finite()
        && frame.width.is_finite()
        && frame.width > 0.0
        && frame.height > 0.0)
        .then_some(Rect { y, ..frame })
}

fn opacity(elapsed: Duration) -> Option<f64> {
    if elapsed >= DURATION {
        return None;
    }
    // Peak early, then fade back to transparent.
    let t = elapsed.as_secs_f64() / DURATION.as_secs_f64();
    let remaining = (1.0 - t).powi(2);
    Some(4.0 * remaining * (1.0 - remaining))
}

#[cfg(target_os = "macos")]
pub(crate) use native::show;

#[cfg(target_os = "macos")]
mod native {
    use std::ptr::NonNull;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Instant;

    use block2::RcBlock;
    use objc2::{MainThreadMarker, MainThreadOnly, rc::autoreleasepool};
    use objc2_app_kit::{
        NSApplication, NSBackingStoreType, NSBox, NSBoxType, NSColor, NSFloatingWindowLevel,
        NSPanel, NSScreen, NSTitlePosition, NSWindowAnimationBehavior,
        NSWindowCollectionBehavior as Behavior, NSWindowStyleMask, NSWorkspace,
    };
    use objc2_foundation::{NSOperationQueue, NSPoint, NSRect, NSSize, NSTimer};

    use super::{Rect, opacity, panel_frame};

    // A later focus request supersedes both queued and visible pulses.
    static GENERATION: AtomicU64 = AtomicU64::new(0);

    pub(crate) fn show(frame: Option<Rect>) {
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
        let Some(frame) = frame else { return };
        let start = Instant::now();
        let block = RcBlock::new(move || {
            autoreleasepool(|_| {
                if let Some(mtm) = MainThreadMarker::new()
                    && generation == GENERATION.load(Ordering::Relaxed)
                    && !NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
                {
                    animate(mtm, frame, start, generation);
                }
            });
        });
        // SAFETY: Only owned, thread-safe values cross to the main queue.
        unsafe { NSOperationQueue::mainQueue().addOperationWithBlock(&block) };
    }

    fn animate(mtm: MainThreadMarker, frame: Rect, start: Instant, generation: u64) {
        let Some(alpha) = opacity(start.elapsed()) else {
            return;
        };
        let _app = NSApplication::sharedApplication(mtm);
        let Some(primary) = NSScreen::screens(mtm).firstObject() else {
            return;
        };
        let Some(frame) = panel_frame(frame, primary.frame().size.height) else {
            return;
        };
        let size = NSSize::new(frame.width, frame.height);
        let panel = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            NSRect::new(NSPoint::new(frame.x, frame.y), size),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: The timer block owns the panel until it leaves the screen.
        unsafe { panel.setReleasedWhenClosed(false) };
        panel.setIgnoresMouseEvents(true);
        panel.setHidesOnDeactivate(false);
        panel.setHasShadow(false);
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        panel.setLevel(NSFloatingWindowLevel);
        panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
        panel.setCollectionBehavior(
            Behavior::MoveToActiveSpace
                | Behavior::FullScreenAuxiliary
                | Behavior::Transient
                | Behavior::IgnoresCycle,
        );

        let ring = NSBox::initWithFrame(NSBox::alloc(mtm), NSRect::new(NSPoint::ZERO, size));
        ring.setBoxType(NSBoxType::Custom);
        ring.setTitlePosition(NSTitlePosition::NoTitle);
        ring.setFillColor(&NSColor::clearColor());
        ring.setBorderColor(&NSColor::controlAccentColor());
        ring.setBorderWidth(4.0);
        ring.setCornerRadius(10.0);
        panel.setContentView(Some(&ring));
        panel.setAlphaValue(alpha);
        panel.orderFrontRegardless();
        panel.display();

        let tick = RcBlock::new(move |timer: NonNull<NSTimer>| {
            if generation == GENERATION.load(Ordering::Relaxed)
                && let Some(alpha) = opacity(start.elapsed())
            {
                panel.setAlphaValue(alpha);
            } else {
                panel.orderOut(None);
                // SAFETY: The run loop supplies the live timer during its callback.
                unsafe { timer.as_ref() }.invalidate();
            }
        });
        // SAFETY: The main run loop retains the timer and runs the block on this thread.
        unsafe { NSTimer::scheduledTimerWithTimeInterval_repeats_block(1.0 / 60.0, true, &tick) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_requires_a_change_and_opt_out_skips_the_probe() {
        assert!(should_show(FocusPulse::default(), || Some(false)));
        assert!(!should_show(FocusPulse::On, || Some(true)));
        assert!(!should_show(FocusPulse::On, || None));
        assert!(!should_show(FocusPulse::Off, || panic!(
            "unexpected focus probe"
        )));
    }

    #[test]
    fn pulse_brightens_then_fades_and_expires_even_after_missed_frames() {
        assert_eq!(opacity(Duration::ZERO), Some(0.0));
        let peak = opacity(Duration::from_millis(120)).unwrap();
        assert!((0.99..=1.0).contains(&peak));
        assert!(opacity(Duration::from_millis(300)).unwrap() < peak / 2.0);
        assert_eq!(opacity(DURATION), None);
        assert_eq!(opacity(Duration::from_secs(1)), None);
    }

    #[test]
    fn outline_keeps_the_window_bounds_on_displays_above_and_left() {
        let frame = Rect {
            x: -640.0,
            y: -300.0,
            width: 600.0,
            height: 200.0,
        };
        assert_eq!(panel_frame(frame, 900.0), Some(Rect { y: 1000.0, ..frame }));
        assert_eq!(
            panel_frame(
                Rect {
                    width: 0.0,
                    ..frame
                },
                900.0
            ),
            None
        );
    }
}
