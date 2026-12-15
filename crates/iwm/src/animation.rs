//! Synchronous animations for the command worker, not the keyboard tap.

use std::time::{Duration, Instant};

const FRAME: Duration = Duration::from_millis(20);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Easing {
    EaseInOut,
    EaseOut,
}

impl Easing {
    fn progress(self, t: f64) -> f64 {
        match self {
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),
            Self::EaseOut => t * (2.0 - t),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Animation {
    pub easing: Easing,
    pub duration: Duration,
}

impl Animation {
    /// Render on the calling thread. Skip missed frames and always end at 1.0.
    /// A zero duration renders only the final frame.
    pub fn animate(self, mut render: impl FnMut(Duration, f64)) {
        let Ok(()) = self.try_animate(|elapsed, progress| {
            render(elapsed, progress);
            Ok::<_, std::convert::Infallible>(())
        });
    }

    /// Render each frame to a fallible destination, such as a macOS window.
    ///
    /// # Errors
    /// Stops at the first render error and returns it to the caller.
    pub fn try_animate<E>(
        self,
        mut render: impl FnMut(Duration, f64) -> Result<(), E>,
    ) -> Result<(), E> {
        let start = Instant::now();
        let mut elapsed = Duration::ZERO;
        while elapsed < self.duration {
            let t = elapsed.as_secs_f64() / self.duration.as_secs_f64();
            render(elapsed, self.easing.progress(t))?;
            let now = start.elapsed();
            if now >= self.duration {
                break;
            }
            // Deadlines are relative to the start, not to the previous AX write.
            let next = next_frame(now, self.duration);
            std::thread::sleep(next.saturating_sub(start.elapsed()));
            elapsed = next.max(frame_at(start.elapsed()));
        }
        render(self.duration, 1.0)
    }
}

fn next_frame(elapsed: Duration, duration: Duration) -> Duration {
    frame_at(elapsed).saturating_add(FRAME).min(duration)
}

fn frame_at(elapsed: Duration) -> Duration {
    // The frame interval divides a second evenly.
    let remainder = elapsed.subsec_nanos() % FRAME.subsec_nanos();
    elapsed.saturating_sub(Duration::from_nanos(u64::from(remainder)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_match_the_one_third_examples() {
        let t = 1.0 / 3.0;
        assert!((Easing::EaseInOut.progress(t) - 7.0 / 27.0).abs() < 1e-12);
        assert!((Easing::EaseOut.progress(t) - 5.0 / 9.0).abs() < 1e-12);
    }

    #[test]
    fn zero_duration_renders_only_the_destination() {
        let mut frames = Vec::new();
        Animation {
            duration: Duration::ZERO,
            easing: Easing::EaseOut,
        }
        .animate(|time, progress| frames.push((time, progress)));
        assert_eq!(frames, [(Duration::ZERO, 1.0)]);
    }

    #[test]
    fn missed_frames_and_partial_last_intervals_use_absolute_deadlines() {
        let duration = Duration::from_millis(95);
        assert_eq!(
            next_frame(Duration::from_millis(57), duration),
            Duration::from_millis(60)
        );
        assert_eq!(next_frame(Duration::from_millis(80), duration), duration);
    }
}
