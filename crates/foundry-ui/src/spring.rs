//! Critically damped springs for UI motion.
//!
//! A spring is stepped with the exact solution of a critically damped
//! oscillator, so long or uneven frames cannot overshoot or diverge. Each
//! preset is named by how long it takes to settle.

/// The longest frame a caller should feed to `step`, in seconds. A gap longer
/// than this (a stalled or hidden window) is treated as this long, so motion
/// resumes where it was instead of jumping.
pub const LONGEST_STEP: f64 = 0.05;

/// How stiff a spring is: its natural angular frequency, in radians per second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tune {
    pub omega: f64,
}

impl Tune {
    /// A spring that settles within about 0.1% of its travel in `seconds`.
    /// A critically damped spring's error falls below 0.1% at ωt ≈ 9.23.
    pub const fn settling_in(seconds: f64) -> Self {
        Self {
            omega: 9.233 / seconds,
        }
    }
}

/// Small, immediate moves: a press or a toggle.
pub const QUICK: Tune = Tune::settling_in(0.09);
/// A selection gliding between neighbours.
pub const GLIDE: Tune = Tune::settling_in(0.18);

/// Within this distance, and below this speed per second, a spring counts as
/// landed and snaps to its target.
const REST_DISTANCE: f64 = 0.01;
const REST_SPEED: f64 = 0.5;

#[derive(Clone, Debug)]
pub struct Spring {
    pub tune: Tune,
    pub position: f64,
    pub velocity: f64,
    pub target: f64,
}

impl Spring {
    /// A spring resting at `value`.
    pub fn new(tune: Tune, value: f64) -> Self {
        Self {
            tune,
            position: value,
            velocity: 0.,
            target: value,
        }
    }

    pub fn landed(&self) -> bool {
        self.position == self.target && self.velocity == 0.
    }

    /// Moves straight to `value` and stops there.
    pub fn jump(&mut self, value: f64) {
        self.position = value;
        self.target = value;
        self.velocity = 0.;
    }

    /// Advances `dt` seconds toward the target. Returns true once landed.
    pub fn step(&mut self, dt: f64) -> bool {
        if self.landed() {
            return true;
        }
        let dt = dt.clamp(0., LONGEST_STEP);
        let w = self.tune.omega;
        // x(t) = target + (a + b·t)·e^(−ωt), with a the offset and b chosen so
        // that x'(0) is the current velocity.
        let a = self.position - self.target;
        let b = self.velocity + w * a;
        let decay = (-w * dt).exp();
        self.position = self.target + (a + b * dt) * decay;
        self.velocity = (b - w * (a + b * dt)) * decay;
        if (self.position - self.target).abs() < REST_DISTANCE && self.velocity.abs() < REST_SPEED {
            self.jump(self.target);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resting_spring_is_landed() {
        let mut spring = Spring::new(GLIDE, 4.);
        assert!(spring.landed());
        assert!(spring.step(1. / 60.));
        assert_eq!(spring.position, 4.);
    }

    #[test]
    fn glides_to_its_target_without_overshoot_and_lands() {
        let mut spring = Spring::new(GLIDE, 0.);
        spring.target = 100.;
        let mut previous = 0.;
        let mut elapsed = 0.;
        while !spring.step(1. / 120.) {
            assert!(
                spring.position >= previous,
                "critically damped motion is monotonic"
            );
            assert!(spring.position <= 100.);
            previous = spring.position;
            elapsed += 1. / 120.;
            assert!(elapsed < 1., "settles well within a second");
        }
        assert_eq!(spring.position, 100.);
        assert!(
            elapsed > 0.1 && elapsed < 0.3,
            "settles near its preset time: {elapsed}"
        );
    }

    #[test]
    fn a_long_frame_counts_as_the_longest_step() {
        let mut stalled = Spring::new(GLIDE, 0.);
        stalled.target = 100.;
        stalled.step(10.);
        let mut capped = Spring::new(GLIDE, 0.);
        capped.target = 100.;
        capped.step(LONGEST_STEP);
        assert_eq!(stalled.position, capped.position);
    }

    #[test]
    fn retargeting_mid_flight_keeps_its_velocity() {
        let mut spring = Spring::new(QUICK, 0.);
        spring.target = 10.;
        spring.step(0.02);
        let moving = spring.velocity;
        assert!(moving > 0.);
        spring.target = 20.;
        assert_eq!(spring.velocity, moving);
        while !spring.step(1. / 60.) {}
        assert_eq!(spring.position, 20.);
    }
}
