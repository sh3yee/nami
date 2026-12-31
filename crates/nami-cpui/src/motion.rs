//! Interruptible critically-damped spring physics for smooth native UI motion,
//! inspired by pure-Rust compositor shells (`fursonek/smooth`).
//!
//! Springs can be retargeted mid-flight without visual jumps because current position
//! and velocity are carried continuously into the new equilibrium.

/// Tuning parameters for a harmonic spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpringConfig {
    /// Hooke stiffness constant (higher = faster response).
    pub stiffness: f32,
    /// Viscous damping constant (near `2 * sqrt(stiffness)` gives critically damped motion).
    pub damping: f32,
    /// Position & velocity convergence threshold below which the spring snaps to its target.
    pub epsilon: f32,
}

impl Default for SpringConfig {
    fn default() -> Self {
        Self::snappy()
    }
}

impl SpringConfig {
    /// Crisp, responsive spring for segmented pills, active tabs, switches, and hover highlights.
    pub const fn snappy() -> Self {
        Self {
            stiffness: 420.0,
            damping: 36.0,
            epsilon: 0.05,
        }
    }

    /// Calm, smooth spring for floating sidebars, inspector drawers, and modal glass sheets.
    pub const fn gentle() -> Self {
        Self {
            stiffness: 260.0,
            damping: 30.0,
            epsilon: 0.05,
        }
    }

    /// Slightly lively tactile spring for compact buttons and micro-interactions.
    pub const fn bouncy() -> Self {
        Self {
            stiffness: 380.0,
            damping: 25.0,
            epsilon: 0.05,
        }
    }

    /// Fine-epsilon gentle spring for normalized `0.0..=1.0` drawer/island slide progress.
    pub const fn unit_gentle() -> Self {
        Self {
            stiffness: 290.0,
            damping: 32.0,
            epsilon: 0.002,
        }
    }

    /// Fine-epsilon snappy spring for normalized `0.0..=1.0` segmented pills and modal glass sheets.
    pub const fn unit_snappy() -> Self {
        Self {
            stiffness: 440.0,
            damping: 35.0,
            epsilon: 0.002,
        }
    }

    /// Crisp Apple-style modal sheet spring (`0.0..=1.0`, ~150ms critically-damped settle) for
    /// Settings, Spotlight, Export, and confirmation dialogs.
    pub const fn modal() -> Self {
        Self {
            stiffness: 620.0,
            damping: 48.0,
            epsilon: 0.004,
        }
    }

    /// Snappy popover spring (`0.0..=1.0`, ~115ms critically-damped settle) for menus, dropdowns,
    /// toolbars, and Find bar.
    pub const fn popover() -> Self {
        Self {
            stiffness: 850.0,
            damping: 56.0,
            epsilon: 0.005,
        }
    }

    /// Critically damped scroll momentum spring for smooth wheel & outline-jump gliding.
    pub const fn scroll() -> Self {
        Self {
            stiffness: 300.0,
            damping: 34.0,
            epsilon: 0.25,
        }
    }
}

/// One-dimensional interruptible damped spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    value: f32,
    velocity: f32,
    target: f32,
    config: SpringConfig,
}

impl Spring {
    /// Creates a spring resting at `initial` with `config`.
    pub const fn new(initial: f32, config: SpringConfig) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            config,
        }
    }

    /// Current animated value.
    pub const fn value(&self) -> f32 {
        self.value
    }

    /// Current target equilibrium value.
    pub const fn target(&self) -> f32 {
        self.target
    }

    /// Current instantaneous velocity (units per second).
    pub const fn velocity(&self) -> f32 {
        self.velocity
    }

    /// Updates the target without resetting current position or momentum.
    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    /// Immediately places the spring at `value` with zero velocity.
    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Returns `true` when the spring has converged to its target.
    pub fn is_settled(&self) -> bool {
        (self.target - self.value).abs() <= self.config.epsilon
            && self.velocity.abs() <= self.config.epsilon
    }

    /// Advances the spring by `dt_secs` using fixed-substep semi-implicit Euler integration
    /// so frame hiccups can never cause numerical explosion. Returns `true` if still animating.
    pub fn step(&mut self, dt_secs: f32) -> bool {
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        let dt = dt_secs.clamp(0.0, 0.1);
        if dt == 0.0 {
            return true;
        }
        const MAX_SUBSTEP: f32 = 1.0 / 240.0;
        let steps = (dt / MAX_SUBSTEP).ceil().max(1.0) as usize;
        let h = dt / steps as f32;
        for _ in 0..steps {
            let displacement = self.value - self.target;
            let accel = -self.config.stiffness * displacement - self.config.damping * self.velocity;
            self.velocity += accel * h;
            self.value += self.velocity * h;
        }
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }
}

/// Two-dimensional spring pair, convenient for sliding pills `(x, width)` or `(x, y)` motion.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring2D {
    /// First animated axis (e.g. `x`).
    pub a: Spring,
    /// Second animated axis (e.g. `width` or `y`).
    pub b: Spring,
}

impl Spring2D {
    /// Creates a 2D spring resting at `(a, b)`.
    pub const fn new(a: f32, b: f32, config: SpringConfig) -> Self {
        Self {
            a: Spring::new(a, config),
            b: Spring::new(b, config),
        }
    }

    /// Updates both targets while preserving live momentum.
    pub fn set_target(&mut self, a: f32, b: f32) {
        self.a.set_target(a);
        self.b.set_target(b);
    }

    /// Immediately snaps both axes to `(a, b)`.
    pub fn snap(&mut self, a: f32, b: f32) {
        self.a.snap(a);
        self.b.snap(b);
    }

    /// Returns the current `(a, b)` coordinates.
    pub const fn values(&self) -> (f32, f32) {
        (self.a.value(), self.b.value())
    }

    /// Advances both axes by `dt_secs`, returning `true` while either axis is still moving.
    pub fn step(&mut self, dt_secs: f32) -> bool {
        let a = self.a.step(dt_secs);
        let b = self.b.step(dt_secs);
        a || b
    }

    /// Returns `true` when both axes have settled.
    pub fn is_settled(&self) -> bool {
        self.a.is_settled() && self.b.is_settled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_cleanly_to_target() {
        let mut s = Spring::new(0.0, SpringConfig::snappy());
        s.set_target(120.0);
        assert!(!s.is_settled());
        for _ in 0..90 {
            s.step(1.0 / 60.0);
        }
        assert!(s.is_settled());
        assert_eq!(s.value(), 120.0);
        assert_eq!(s.velocity(), 0.0);
    }

    #[test]
    fn spring_retarget_mid_flight_preserves_continuity() {
        let mut s = Spring::new(0.0, SpringConfig::gentle());
        s.set_target(200.0);
        for _ in 0..8 {
            s.step(1.0 / 60.0);
        }
        let pos_before = s.value();
        let vel_before = s.velocity();
        assert!(pos_before > 0.0 && pos_before < 200.0);
        assert!(vel_before > 0.0);

        s.set_target(40.0);
        assert_eq!(s.value(), pos_before);
        assert_eq!(s.velocity(), vel_before);

        for _ in 0..120 {
            s.step(1.0 / 60.0);
        }
        assert!(s.is_settled());
        assert_eq!(s.value(), 40.0);
    }

    #[test]
    fn spring_handles_large_frame_dt_without_instability() {
        let mut s = Spring::new(0.0, SpringConfig::bouncy());
        s.set_target(100.0);
        s.step(5.0);
        assert!(s.value().is_finite());
        assert!(s.value() > 0.0 && s.value() < 150.0);
    }

    #[test]
    fn unit_and_scroll_spring_presets_settle_cleanly() {
        let mut drawer = Spring::new(0.0, SpringConfig::unit_gentle());
        drawer.set_target(1.0);
        for _ in 0..120 {
            drawer.step(1.0 / 120.0);
        }
        assert!(drawer.is_settled());
        assert_eq!(drawer.value(), 1.0);

        let mut modal = Spring::new(0.0, SpringConfig::unit_snappy());
        modal.set_target(1.0);
        for _ in 0..90 {
            modal.step(1.0 / 120.0);
        }
        assert!(modal.is_settled());
        assert_eq!(modal.value(), 1.0);

        let mut scroll = Spring::new(0.0, SpringConfig::scroll());
        scroll.set_target(360.0);
        for _ in 0..180 {
            scroll.step(1.0 / 120.0);
        }
        assert!(scroll.is_settled());
        assert_eq!(scroll.value(), 360.0);
    }

    #[test]
    fn modal_and_popover_presets_settle_smoothly_without_overshoot() {
        let mut modal = Spring::new(0.0, SpringConfig::modal());
        modal.set_target(1.0);
        let mut max_modal = 0.0_f32;
        for _ in 0..80 {
            modal.step(1.0 / 120.0);
            max_modal = max_modal.max(modal.value());
        }
        assert!(modal.is_settled());
        assert_eq!(modal.value(), 1.0);
        assert!(max_modal <= 1.04);

        let mut popover = Spring::new(0.0, SpringConfig::popover());
        popover.set_target(1.0);
        let mut max_popover = 0.0_f32;
        for _ in 0..60 {
            popover.step(1.0 / 120.0);
            max_popover = max_popover.max(popover.value());
        }
        assert!(popover.is_settled());
        assert_eq!(popover.value(), 1.0);
        assert!(max_popover <= 1.04);
    }
}
