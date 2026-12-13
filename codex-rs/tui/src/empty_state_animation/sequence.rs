//! Timing and easing for the OVRIN Crescent diagonal sweep and focus fades.

use std::time::Duration;

pub(super) const STATIC_FADE: Duration = Duration::from_millis(/*millis*/ 280);
pub(super) const STATIC_OPACITY: f32 = 0.90;
// One smooth diagonal metallic gold light-band sweep across the OVRIN Crescent.
pub(super) const LOOP_SECONDS: f64 = 1.1;
pub(super) const SPIN_DURATION: Duration = Duration::from_millis(/*millis*/ 1_100);

pub(super) fn static_opacity(elapsed: Duration, from: f32) -> f32 {
    STATIC_OPACITY + (from - STATIC_OPACITY) * (1.0 - progress(elapsed, STATIC_FADE)) as f32
}

pub(super) fn progress(elapsed: Duration, duration: Duration) -> f64 {
    let t = (elapsed.as_secs_f64() / duration.as_secs_f64()).min(/*other*/ 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}
