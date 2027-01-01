//! Window resize animation (`M6-2`, `docs/07` M6-2, `docs/04` §6.9, `docs/09`
//! U-11).
//!
//! `animateWindowResizes` (default `false`) tweens the top-level window frame
//! from the current frame to the target frame instead of jumping to it. The
//! tween is a pure value ([`FrameTween`]: duration, easing, per-frame sample);
//! [`ResizeAnimator`] owns the running tween and writes one `SetWindowPos` per
//! frame through [`WinWindow::set_frame`].
//!
//! The coordinator never sleeps: it schedules `DaemonMsg::AnimationTick` with a
//! delayed message for [`FRAME_INTERVAL`] (60 fps) and calls
//! [`ResizeAnimator::step`] on each tick. The coordinator thread stays free for
//! input while the frame is animating.
//!
//! The animation is disabled when
//!
//! * `animateWindowResizes` is off (`should_animate_window_resizes`);
//! * the system "Show animations in Windows" setting is off
//!   (`SPI_GETCLIENTAREAANIMATION`, [`loop_win::registry::client_area_animations_enabled`]);
//! * the resize would not change the frame.
//!
//! In all three cases the caller falls back to the instantaneous write.

use std::time::{Duration, Instant};

use loop_core::config::Settings;
use loop_core::geom::Rect;
use loop_win::WinWindow;

/// Frame interval of the tween: 60 fps (`16.67 ms`).
pub const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);
/// Fewest frames a tween spans (tiny frame changes): eight frames.
pub const MIN_FRAMES: u32 = 8;
/// Most frames a tween spans (large or cross-screen moves): thirteen frames.
pub const MAX_FRAMES: u32 = 13;
/// Shortest tween duration: [`MIN_FRAMES`] frames at 60 fps.
pub const MIN_DURATION: Duration = Duration::from_micros(16_667 * MIN_FRAMES as u64);
/// Longest tween duration: [`MAX_FRAMES`] frames at 60 fps (about 217 ms).
pub const MAX_DURATION: Duration = Duration::from_micros(16_667 * MAX_FRAMES as u64);
/// `travel_distance` (px) at which the tween reaches [`MAX_DURATION`].
pub const FULL_TRAVEL_PX: f64 = 1200.0;

/// Whether a resize should be animated: `animateWindowResizes` on **and** the
/// system "show animations" flag on (`docs/07` M6-2, `docs/09` U-11).
///
/// `system_animations` comes from
/// [`loop_win::registry::client_area_animations_enabled`]
/// (`SPI_GETCLIENTAREAANIMATION`). Either switch off falls back to the
/// instantaneous `SetWindowPos` write.
pub fn should_animate_window_resizes(settings: &Settings, system_animations: bool) -> bool {
    settings.animate_window_resizes && system_animations
}

/// Cubic ease-out: fast start, soft landing, `ease_out_cubic(0) == 0`,
/// `ease_out_cubic(1) == 1`. Values outside `0..=1` (and NaN) are clamped.
pub fn ease_out_cubic(t: f64) -> f64 {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let remaining = 1.0 - t;
    1.0 - remaining * remaining * remaining
}

/// How far the frame has to travel: the sum of the position and size deltas in
/// pixels. Drives [`tween_duration`].
pub fn travel_distance(from: Rect, to: Rect) -> f64 {
    (to.origin.x - from.origin.x).abs()
        + (to.origin.y - from.origin.y).abs()
        + (to.size.width - from.size.width).abs()
        + (to.size.height - from.size.height).abs()
}

/// Tween duration for a frame change: linear in [`travel_distance`], clamped
/// to [`MIN_DURATION`]..=[`MAX_DURATION`] and rounded up to whole
/// [`FRAME_INTERVAL`]s. A frame change without travel has no duration.
pub fn tween_duration(from: Rect, to: Rect) -> Duration {
    let travel = travel_distance(from, to);
    if !travel.is_finite() || travel <= 0.0 {
        return Duration::ZERO;
    }
    let unit = (travel / FULL_TRAVEL_PX).clamp(0.0, 1.0);
    let extra_frames = f64::from(MAX_FRAMES - MIN_FRAMES);
    let frames = MIN_FRAMES + (unit * extra_frames).ceil().min(extra_frames) as u32;
    FRAME_INTERVAL * frames
}

/// Interpolates between `from` and `to` at progress `t` (`0..=1`, clamped).
///
/// The result is rounded to whole pixels so each `SetWindowPos` frame is stable
/// and the window never shimmers on sub-pixel values.
pub fn interpolate_rect(from: Rect, to: Rect, t: f64) -> Rect {
    let t = if t.is_finite() {
        t.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if t <= 0.0 {
        return from;
    }
    if t >= 1.0 {
        return to;
    }
    let lerp = |a: f64, b: f64| a + (b - a) * t;
    Rect::new(
        lerp(from.origin.x, to.origin.x).round(),
        lerp(from.origin.y, to.origin.y).round(),
        lerp(from.size.width, to.size.width).round(),
        lerp(from.size.height, to.size.height).round(),
    )
}

/// One frame tween: `from` → `to` over `duration`, starting at `start`, eased
/// with [`ease_out_cubic`]. Pure value; the clock is always passed in.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FrameTween {
    from: Rect,
    to: Rect,
    start: Instant,
    duration: Duration,
}

impl FrameTween {
    /// Starts a tween from `from` to `to` at `start` with the duration
    /// [`tween_duration`] picks for the travel distance.
    pub fn new(from: Rect, to: Rect, start: Instant) -> Self {
        Self {
            from,
            to,
            start,
            duration: tween_duration(from, to),
        }
    }

    /// Overrides the duration (tests, fixed-duration callers).
    pub fn with_duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    /// The frame the tween started from.
    pub fn from(&self) -> Rect {
        self.from
    }

    /// The target frame.
    pub fn to(&self) -> Rect {
        self.to
    }

    /// The instant the first frame is sampled from.
    pub fn start(&self) -> Instant {
        self.start
    }

    /// The tween's duration.
    pub fn duration(&self) -> Duration {
        self.duration
    }

    /// The instant the tween ends (`start + duration`).
    pub fn end(&self) -> Instant {
        self.start + self.duration
    }

    /// Linear time progress at `now`, `0.0..=1.0`.
    pub fn progress(&self, now: Instant) -> f64 {
        if self.duration.is_zero() {
            return 1.0;
        }
        let elapsed = now.saturating_duration_since(self.start);
        (elapsed.as_secs_f64() / self.duration.as_secs_f64()).clamp(0.0, 1.0)
    }

    /// Eased progress at `now` (`ease_out_cubic` of [`Self::progress`]).
    pub fn eased(&self, now: Instant) -> f64 {
        ease_out_cubic(self.progress(now))
    }

    /// The frame at `now`. Before the start it is `from`, at or after the end
    /// it is `to` exactly.
    pub fn frame_at(&self, now: Instant) -> Rect {
        if now >= self.end() {
            return self.to;
        }
        if now <= self.start {
            return self.from;
        }
        interpolate_rect(self.from, self.to, self.eased(now))
    }

    /// Whether the tween has reached its end at `now`.
    pub fn is_finished(&self, now: Instant) -> bool {
        now >= self.end()
    }

    /// The next frame deadline after `now`: one [`FRAME_INTERVAL`] later,
    /// clamped to [`Self::end`] so the last tick lands exactly on the target.
    pub fn next_frame_time(&self, now: Instant) -> Instant {
        let next = now + FRAME_INTERVAL;
        if next >= self.end() { self.end() } else { next }
    }
}

/// Result of [`ResizeAnimator::step`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub enum AnimationStep {
    /// Nothing is animating.
    Idle,
    /// One intermediate frame was written; more follow at `next`.
    Advanced {
        /// The frame that was written.
        frame: Rect,
        /// When to call [`ResizeAnimator::step`] again.
        next: Instant,
    },
    /// The final frame was written (the exact target); the tween is over.
    Finished {
        /// The target frame.
        frame: Rect,
    },
}

/// Owns the running resize tween and writes its frames (`M6-2`).
///
/// The coordinator drives it: `apply` starts the tween, the coordinator
/// schedules `DaemonMsg::AnimationTick` for [`Self::pending_deadline`] and
/// calls [`Self::step`] until it reports [`AnimationStep::Finished`].
#[derive(Clone, Debug)]
pub struct ResizeAnimator {
    tween: Option<FrameTween>,
    window: Option<WinWindow>,
    last_frame: Option<Rect>,
    next_tick: Option<Instant>,
    system_animations: bool,
}

impl Default for ResizeAnimator {
    fn default() -> Self {
        Self::new(true)
    }
}

impl ResizeAnimator {
    /// Creates an animator. `system_animations` is the
    /// `SPI_GETCLIENTAREAANIMATION` flag (`docs/09` U-11).
    pub fn new(system_animations: bool) -> Self {
        Self {
            tween: None,
            window: None,
            last_frame: None,
            next_tick: None,
            system_animations,
        }
    }

    /// Whether the system "show animations" flag is on.
    pub fn system_animations(&self) -> bool {
        self.system_animations
    }

    /// Updates the system flag (startup, settings reload). Turning it off
    /// cancels a running tween: the frame engine then writes frames instantly.
    pub fn set_system_animations(&mut self, enabled: bool) {
        self.system_animations = enabled;
        if !enabled {
            self.cancel();
        }
    }

    /// Whether a tween is running.
    pub fn is_animating(&self) -> bool {
        self.tween.is_some()
    }

    /// The frame the running tween is heading for.
    pub fn target(&self) -> Option<Rect> {
        self.tween.map(|tween| tween.to())
    }

    /// The frame written last, while a tween runs.
    pub fn last_frame(&self) -> Option<Rect> {
        self.last_frame
    }

    /// The window whose frame is animating.
    pub fn window(&self) -> Option<WinWindow> {
        self.window
    }

    /// The next [`Self::step`] deadline, when a tween is running. The
    /// coordinator schedules `DaemonMsg::AnimationTick` for it.
    pub fn pending_deadline(&self) -> Option<Instant> {
        self.tween?;
        self.next_tick
    }

    /// Stops the running tween without writing anything else.
    pub fn cancel(&mut self) {
        self.tween = None;
        self.next_tick = None;
    }

    /// Starts `tween` for `window`: writes the first frame and returns the next
    /// tick deadline, or `None` when the tween finished (or failed) on the
    /// first frame. A running tween is replaced.
    pub fn start(&mut self, window: WinWindow, tween: FrameTween, now: Instant) -> Option<Instant> {
        self.window = Some(window);
        self.last_frame = None;
        self.tween = Some(tween);
        self.next_tick = None;
        match self.step(now) {
            AnimationStep::Advanced { next, .. } => Some(next),
            AnimationStep::Finished { .. } | AnimationStep::Idle => None,
        }
    }

    /// Writes the frame for `now` and reports what comes next.
    ///
    /// The last step writes the exact target frame, so a tween always ends on
    /// the frame the resize computed. A failed write ends the tween and
    /// reports [`AnimationStep::Finished`]: the caller keeps the target frame
    /// as the intended frame (the next action re-reads the real one).
    pub fn step(&mut self, now: Instant) -> AnimationStep {
        let (Some(tween), Some(window)) = (self.tween, self.window) else {
            self.next_tick = None;
            return AnimationStep::Idle;
        };
        let finished = tween.is_finished(now);
        let frame = if finished {
            tween.to()
        } else {
            tween.frame_at(now)
        };
        if self.last_frame != Some(frame) {
            if let Err(error) = window.set_frame(frame) {
                tracing::warn!(
                    "animation: frame write for window {:#x} failed: {error}",
                    window.hwnd.0 as usize
                );
                self.cancel();
                return AnimationStep::Finished { frame };
            }
            self.last_frame = Some(frame);
        }
        if finished {
            self.cancel();
            AnimationStep::Finished { frame }
        } else {
            let next = tween.next_frame_time(now);
            self.next_tick = Some(next);
            AnimationStep::Advanced { frame, next }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use loop_core::config::Settings;

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, w, h)
    }

    #[test]
    fn ease_out_cubic_endpoints_and_curve() {
        assert_eq!(ease_out_cubic(0.0), 0.0);
        assert_eq!(ease_out_cubic(1.0), 1.0);
        assert!((ease_out_cubic(0.5) - 0.875).abs() < 1e-12);
        // Clamped outside 0..=1 and on NaN.
        assert_eq!(ease_out_cubic(-2.0), 0.0);
        assert_eq!(ease_out_cubic(2.0), 1.0);
        assert_eq!(ease_out_cubic(f64::NAN), 1.0);
        // Monotonic and front-loaded.
        let mut previous = 0.0;
        for step in 1..=10 {
            let value = ease_out_cubic(f64::from(step) / 10.0);
            assert!(value >= previous, "not monotonic at {step}");
            assert!(value >= f64::from(step) / 10.0, "not ease-out at {step}");
            previous = value;
        }
    }

    #[test]
    fn interpolate_rect_moves_and_rounds_to_pixels() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(200.0, 100.0, 300.0, 500.0);
        assert_eq!(interpolate_rect(from, to, 0.0), from);
        assert_eq!(interpolate_rect(from, to, 1.0), to);
        // Clamped outside 0..=1.
        assert_eq!(interpolate_rect(from, to, -1.0), from);
        assert_eq!(interpolate_rect(from, to, 3.0), to);
        let half = interpolate_rect(from, to, 0.5);
        assert_eq!(half, rect(100.0, 50.0, 200.0, 300.0));
        // A fractional progress rounds to whole pixels.
        let third = interpolate_rect(from, to, 1.0 / 3.0);
        assert_eq!(third.origin.x, 67.0);
        assert_eq!(third.origin.x.fract(), 0.0);
        // The target itself is returned unchanged at t = 1 even when fractional.
        let fractional = rect(10.5, 20.25, 300.75, 400.5);
        assert_eq!(interpolate_rect(from, fractional, 1.0), fractional);
    }

    #[test]
    fn travel_distance_sums_position_and_size_deltas() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        assert_eq!(travel_distance(from, from), 0.0);
        assert_eq!(travel_distance(from, rect(10.0, 0.0, 100.0, 100.0)), 10.0);
        assert_eq!(travel_distance(from, rect(0.0, -5.0, 110.0, 85.0)), 30.0);
    }

    #[test]
    fn tween_duration_scales_between_the_bounds_and_snaps_to_frames() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        // No travel: no duration.
        assert_eq!(tween_duration(from, from), Duration::ZERO);
        // Short move: one frame above the minimum (the frames are rounded up).
        let small = tween_duration(from, rect(1.0, 0.0, 100.0, 100.0));
        assert_eq!(small, MIN_DURATION + FRAME_INTERVAL);
        assert_eq!(small, FRAME_INTERVAL * (MIN_FRAMES + 1));
        assert!(small >= Duration::from_millis(100));
        // Very long move: the maximum duration.
        let huge = tween_duration(from, rect(9000.0, 4000.0, 5000.0, 4000.0));
        assert_eq!(huge, MAX_DURATION);
        assert!(huge <= Duration::from_millis(250));
        // Monotonic in travel and always a whole number of 60 fps frames.
        let mut previous = Duration::ZERO;
        for travel in [1.0, 50.0, 200.0, 600.0, 1200.0, 2400.0] {
            let duration = tween_duration(from, rect(travel, 0.0, 100.0, 100.0));
            assert!(duration >= previous, "not monotonic at {travel}");
            assert!(duration >= MIN_DURATION && duration <= MAX_DURATION);
            assert_eq!(duration.as_nanos() % FRAME_INTERVAL.as_nanos(), 0);
            previous = duration;
        }
        // Non-finite targets never produce a duration.
        assert_eq!(
            tween_duration(from, rect(f64::NAN, 0.0, 100.0, 100.0)),
            Duration::ZERO
        );
    }

    #[test]
    fn should_animate_window_resizes_needs_both_switches() {
        let off = Settings::default();
        assert!(!off.animate_window_resizes);
        assert!(!should_animate_window_resizes(&off, true));
        assert!(!should_animate_window_resizes(&off, false));

        let on = Settings {
            animate_window_resizes: true,
            ..Settings::default()
        };
        assert!(should_animate_window_resizes(&on, true));
        // System animations off (`SPI_GETCLIENTAREAANIMATION == false`).
        assert!(!should_animate_window_resizes(&on, false));
    }

    #[test]
    fn frame_tween_samples_the_eased_interpolation() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(100.0, 0.0, 100.0, 100.0);
        let start = Instant::now();
        let tween = FrameTween::new(from, to, start);
        assert_eq!(tween.from(), from);
        assert_eq!(tween.to(), to);
        assert_eq!(tween.start(), start);
        assert_eq!(tween.duration(), tween_duration(from, to));
        assert_eq!(tween.end(), start + tween.duration());

        // Before the start and after the end the frame is exact.
        assert_eq!(tween.frame_at(start), from);
        assert_eq!(tween.frame_at(tween.end()), to);
        assert_eq!(tween.frame_at(tween.end() + Duration::from_secs(1)), to);
        assert!(tween.is_finished(tween.end()));
        assert!(!tween.is_finished(tween.end() - Duration::from_millis(1)));

        // Half way through the duration the eased progress is 0.875 → x ≈ 88.
        let half = tween.duration() / 2;
        let now = start + half;
        assert!((tween.progress(now) - 0.5).abs() < 0.01);
        assert!((tween.eased(now) - 0.875).abs() < 0.01);
        let frame = tween.frame_at(now);
        assert!(
            (frame.origin.x - 87.5).abs() <= 1.0,
            "x was {}",
            frame.origin.x
        );
        assert_eq!(frame.size, from.size);

        // Frames advance monotonically towards the target.
        let mut previous = from.origin.x;
        let mut at = start;
        while at < tween.end() {
            at += FRAME_INTERVAL;
            let x = tween.frame_at(at).origin.x;
            assert!(x >= previous, "frame went backwards at {at:?}");
            previous = x;
        }
        assert_eq!(previous, to.origin.x);
    }

    #[test]
    fn frame_tween_schedules_ticks_at_sixty_fps() {
        let from = rect(0.0, 0.0, 100.0, 100.0);
        let to = rect(1200.0, 0.0, 100.0, 100.0);
        let start = Instant::now();
        let tween = FrameTween::new(from, to, start);
        assert_eq!(tween.duration(), MAX_DURATION);
        // Each tick is one frame interval later, and the last one is clamped to
        // the end of the tween so the final sample is the exact target.
        let first = tween.next_frame_time(start);
        assert_eq!(first, start + FRAME_INTERVAL);
        let near_end = tween.end() - Duration::from_millis(1);
        assert_eq!(tween.next_frame_time(near_end), tween.end());
        assert_eq!(tween.frame_at(tween.next_frame_time(near_end)), to);
        // A fixed duration overrides the travel-based one.
        let fixed = FrameTween::new(from, to, start).with_duration(Duration::from_millis(50));
        assert_eq!(fixed.duration(), Duration::from_millis(50));
        assert_eq!(fixed.end(), start + Duration::from_millis(50));
    }

    #[test]
    fn zero_duration_tween_is_finished_immediately() {
        let frame = rect(10.0, 10.0, 200.0, 200.0);
        let start = Instant::now();
        let tween = FrameTween::new(frame, frame, start);
        assert_eq!(tween.duration(), Duration::ZERO);
        assert_eq!(tween.progress(start), 1.0);
        assert!(tween.is_finished(start));
        assert_eq!(tween.frame_at(start), frame);
        let short = FrameTween::new(frame, frame, start).with_duration(Duration::ZERO);
        assert!(short.is_finished(start));
    }

    #[test]
    fn animator_without_a_tween_is_idle() {
        let mut animator = ResizeAnimator::new(true);
        assert!(animator.system_animations());
        assert!(!animator.is_animating());
        assert_eq!(animator.target(), None);
        assert_eq!(animator.last_frame(), None);
        assert_eq!(animator.window(), None);
        assert_eq!(animator.pending_deadline(), None);
        let now = Instant::now();
        assert_eq!(animator.step(now), AnimationStep::Idle);
        animator.cancel();
        assert!(!animator.is_animating());
    }

    #[test]
    fn system_animations_flag_is_a_plain_switch() {
        let mut animator = ResizeAnimator::new(false);
        assert!(!animator.system_animations());
        animator.set_system_animations(true);
        assert!(animator.system_animations());
        // Default animator assumes the system flag is on.
        assert!(ResizeAnimator::default().system_animations());
        // Turning the flag off cancels: nothing is left to tick.
        animator.set_system_animations(false);
        assert!(!animator.is_animating());
        assert_eq!(animator.pending_deadline(), None);
    }
}
