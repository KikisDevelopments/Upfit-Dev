//! Walk navigation, the part without a window: where the walker is, how it moves, falls,
//! jumps and teleports, and which view comes back at the end. No egui here; `walk_ui` feeds it the
//! keys and the mouse and shows the result.
//!
//! The behaviour and the numbers are those of Blender's Walk Navigation, written from its manual
//! (<https://docs.blender.org/manual/en/latest/editors/3dview/navigate/walk_fly.html>) and from the
//! project's own notes on its behaviour, made from the manual and from reading its source. No code of Blender was used.
//!
//! Space: Y is up, one unit is a metre. Yaw and pitch are those of [`Camera`]: a positive pitch looks down.

use glam::Vec3;

use crate::camera::Camera;
use crate::views::ViewKind;

/// m/s²
pub const GRAVITY: f32 = 9.81;
/// how far the view turns for one count of the mouse
const LOOK: f32 = 0.15 * std::f32::consts::PI / 180.0;
const LOOK_UP: f32 = 85.0 * std::f32::consts::PI / 180.0;
const LOOK_DOWN: f32 = 80.0 * std::f32::consts::PI / 180.0;
/// A longer frame counts as this long: a stall must not throw the walker across the scene.
pub const MAX_STEP: f32 = 0.1;
/// V held this long gives the full jump, a tap gives [`TAP`] of it.
const JUMP_HOLD: f32 = 0.2;
const TAP: f32 = 0.25;
/// Slowest and fastest speed the wheel reaches, m/s.
const SPEED: (f32, f32) = (0.05, 50.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    /// m/s
    pub speed: f32,
    /// Shift multiplies the speed by it, Alt divides by it
    pub factor: f32,
    /// of the eyes above the ground, m
    pub view_height: f32,
    pub jump_height: f32,
    /// seconds the way to a teleport's target takes
    pub teleport_time: f32,
}

impl Default for Settings {
    /// Blender's defaults.
    fn default() -> Self {
        Settings { speed: 2.5, factor: 5.0, view_height: 1.6, jump_height: 0.4, teleport_time: 0.2 }
    }
}

/// The keys held during a step.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Held {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    /// along the world's up (E / Q)
    pub up: bool,
    pub down: bool,
    /// along the view's up (R / F)
    pub local_up: bool,
    pub local_down: bool,
    pub fast: bool,
    pub slow: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub dist: f32,
    /// of the surface, either side
    pub normal: Vec3,
}

/// What the walker can stand on and look at.
pub trait World {
    /// The nearest surface along a ray (`dir` has length 1).
    fn cast(&self, from: Vec3, dir: Vec3) -> Option<Hit>;
    /// Height of the ground where there is nothing else.
    fn floor(&self) -> f32;
}

#[derive(Clone, Copy, Debug)]
struct Glide {
    from: Vec3,
    to: Vec3,
    t: f32,
}

#[derive(Clone, Copy, Debug)]
struct Jump {
    from_y: f32,
    held: f32,
}

#[derive(Clone, Debug)]
pub struct Walk {
    pub set: Settings,
    pub eye: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub gravity: bool,
    /// vertical speed in the air; None = on the ground (or no gravity)
    air: Option<f32>,
    jump: Option<Jump>,
    glide: Option<Glide>,
    /// the view before, exactly
    saved: Camera,
    kind: ViewKind,
}

fn on(b: bool) -> f32 {
    b as u8 as f32
}

/// Yaw and pitch of a fixed view. Straight down or up, the top of the picture gives the heading.
fn angles(forward: Vec3, up: Vec3) -> (f32, f32) {
    let pitch = (-forward.y).clamp(-1.0, 1.0).asin().clamp(-1.55, 1.55);
    let flat = Vec3::new(forward.x, 0.0, forward.z);
    let h = if flat.length() > 1e-3 { flat } else { up * -forward.y.signum() };
    ((-h.x).atan2(-h.z), pitch)
}

impl Walk {
    /// Start from a view. An orthographic one becomes a perspective one that looks the same way at the same size.
    pub fn begin(cam: &Camera, kind: ViewKind, set: Settings) -> Walk {
        let (yaw, pitch) = cam.basis.map_or((cam.yaw, cam.pitch), |(f, u)| angles(f, u));
        // the eye of an orthographic camera is far behind; this is where it is drawn from in perspective
        let eye = cam.target - cam.forward() * cam.dist;
        Walk { set, eye, yaw, pitch, gravity: false, air: None, jump: None, glide: None, saved: *cam, kind }
    }

    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        -Vec3::new(cp * sy, sp, cp * cy)
    }

    /// Standing on something.
    pub fn grounded(&self) -> bool {
        self.gravity && self.air.is_none() && self.glide.is_none()
    }

    /// The mouse moved by so many counts: right turns right, up looks up.
    pub fn look(&mut self, dx: f32, dy: f32) {
        if !dx.is_finite() || !dy.is_finite() {
            return;
        }
        let pi = std::f32::consts::PI;
        self.yaw = (self.yaw - dx * LOOK + pi).rem_euclid(2.0 * pi) - pi;
        // a view that starts steeper than the limit (Top) may stay there, but not go further
        let p = self.pitch + dy * LOOK;
        self.pitch = if dy > 0.0 { p.min(self.pitch.max(LOOK_DOWN)) } else { p.max(self.pitch.min(-LOOK_UP)) };
    }

    /// Wheel steps: 10 % each, 1 % with Alt.
    pub fn change_speed(&mut self, steps: f32, fine: bool) {
        if steps.is_finite() {
            self.set.speed = (self.set.speed * (if fine { 1.01f32 } else { 1.1 }).powf(steps)).clamp(SPEED.0, SPEED.1);
        }
    }

    pub fn change_jump(&mut self, steps: f32) {
        self.set.jump_height = (self.set.jump_height + steps * 0.1).clamp(0.1, 10.0);
    }

    pub fn toggle_gravity(&mut self) {
        self.gravity = !self.gravity;
        self.jump = None;
        self.air = self.gravity.then_some(0.0);
    }

    pub fn jump(&mut self) {
        if self.grounded() {
            self.air = Some((2.0 * GRAVITY * self.set.jump_height).sqrt());
            self.jump = Some(Jump { from_y: self.eye.y, held: 0.0 });
        }
    }

    /// V was let go: early, and the jump stays lower.
    pub fn end_jump(&mut self) {
        let (Some(j), Some(v)) = (self.jump.take(), self.air) else { return };
        if v > 0.0 && j.held < JUMP_HOLD {
            let top = self.set.jump_height * (TAP + (1.0 - TAP) * j.held / JUMP_HOLD);
            let left = (top - (self.eye.y - j.from_y)).max(0.0);
            self.air = Some(v.min((2.0 * GRAVITY * left).sqrt()));
        }
    }

    /// To the surface in the middle of the view, stopping the view height away from it: on a floor you stand,
    /// from a wall you keep that distance. False = nothing there.
    pub fn teleport(&mut self, world: &impl World) -> bool {
        if self.glide.is_some() {
            return false;
        }
        let d = self.forward();
        let Some(h) = world.cast(self.eye, d) else { return false };
        let n = if h.normal.dot(d) > 0.0 { -h.normal } else { h.normal }.normalize_or_zero();
        self.glide = Some(Glide { from: self.eye, to: self.eye + d * h.dist + n * self.set.view_height, t: 0.0 });
        self.jump = None;
        true
    }

    /// Height of what lies below `p`.
    fn ground(&self, world: &impl World, p: Vec3) -> f32 {
        world.cast(p, Vec3::NEG_Y).map_or(world.floor(), |h| (p.y - h.dist).max(world.floor()))
    }

    /// The speed now, with Shift and Alt.
    pub fn speed(&self, h: &Held) -> f32 {
        self.set.speed * if h.fast { self.set.factor } else { 1.0 } / if h.slow { self.set.factor } else { 1.0 }
    }

    /// One frame of `dt` seconds.
    pub fn step(&mut self, dt: f32, h: &Held, world: &impl World) {
        let mut dt = if dt.is_finite() { dt.clamp(0.0, MAX_STEP) } else { 0.0 };
        if let Some(g) = &mut self.glide {
            g.t += dt;
            let all = self.set.teleport_time.max(1e-3);
            self.eye = g.from.lerp(g.to, (g.t / all).min(1.0));
            if g.t < all {
                return;
            }
            // the rest of the frame is walked already
            dt = g.t - all;
            self.glide = None;
            self.air = self.gravity.then_some(0.0);
        }
        let (sy, cy) = self.yaw.sin_cos();
        let right = Vec3::new(cy, 0.0, -sy);
        let fwd = if self.gravity { Vec3::new(-sy, 0.0, -cy) } else { self.forward() };
        let mut dir = fwd * (on(h.forward) - on(h.back)) + right * (on(h.right) - on(h.left));
        if !self.gravity {
            dir += Vec3::Y * (on(h.up) - on(h.down)) + right.cross(fwd) * (on(h.local_up) - on(h.local_down));
        }
        let by = dir.normalize_or_zero() * self.speed(h) * dt;
        self.eye += by;
        if !self.gravity {
            return;
        }
        // looked up from above, so that no speed falls through a thin floor
        let stand = self.ground(world, self.eye) + self.set.view_height;
        match self.air {
            None => {
                let drop = self.eye.y - stand;
                if drop <= by.length().max(1e-3) {
                    // up a step, or down a slope no steeper than 45 degrees
                    self.eye.y = stand;
                } else {
                    self.air = Some(0.0);
                }
            }
            Some(v) => {
                if let Some(j) = &mut self.jump {
                    j.held += dt;
                }
                self.eye.y += v * dt - 0.5 * GRAVITY * dt * dt;
                let v = v - GRAVITY * dt;
                self.air = Some(v);
                if v <= 0.0 && self.eye.y <= stand {
                    self.eye.y = stand;
                    self.air = None;
                    self.jump = None;
                }
            }
        }
    }

    fn at_dist(&self, dist: f32) -> Camera {
        Camera { target: self.eye + self.forward() * dist, yaw: self.yaw, pitch: self.pitch, dist, ortho: false, basis: None, ..self.saved }
    }

    /// The camera to draw with. The field of view stays the view's own. `dist` is free here (the eye counts), and
    /// the camera takes its clipping planes from it: 1 cm near the model, further off a hundredth of the way to it.
    pub fn camera(&self) -> Camera {
        self.at_dist(((self.eye - self.saved.center).length() - self.saved.radius).max(1.0))
    }

    /// Keep the view: the next orbit turns around what is in the middle of it.
    pub fn confirm(&self, world: &impl World) -> Camera {
        let d = self.forward();
        let to = world.cast(self.eye, d).map_or((self.saved.center - self.eye).dot(d), |h| h.dist);
        self.at_dist(to.clamp((self.saved.radius * 0.02).max(0.05), self.saved.radius.max(1.0) * 60.0))
    }

    /// The view before, exactly as it was.
    pub fn cancel(&self) -> (Camera, ViewKind) {
        (self.saved, self.kind)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Flat boxes (min, max) on the ground at `floor`; rays see their tops and sides.
    struct Boxes {
        floor: f32,
        boxes: Vec<(Vec3, Vec3)>,
    }

    impl World for Boxes {
        fn cast(&self, o: Vec3, d: Vec3) -> Option<Hit> {
            let mut best: Option<Hit> = None;
            for (mn, mx) in &self.boxes {
                for k in 0..3 {
                    for (at, s) in [(mn[k], -1.0), (mx[k], 1.0)] {
                        let t = (at - o[k]) / d[k];
                        let p = o + d * t;
                        let inside = (0..3).all(|j| j == k || (p[j] >= mn[j] && p[j] <= mx[j]));
                        if t.is_finite() && t > 1e-5 && inside && best.is_none_or(|b| t < b.dist) {
                            let mut n = Vec3::ZERO;
                            n[k] = s;
                            best = Some(Hit { dist: t, normal: n });
                        }
                    }
                }
            }
            best
        }
        fn floor(&self) -> f32 {
            self.floor
        }
    }

    fn empty() -> Boxes {
        Boxes { floor: 0.0, boxes: vec![] }
    }
    /// A block 1 m high, 2 m wide, from z = -4 to -2 (straight ahead of [`at`]).
    fn block() -> Boxes {
        Boxes { floor: 0.0, boxes: vec![(Vec3::new(-1.0, 0.0, -4.0), Vec3::new(1.0, 1.0, -2.0))] }
    }
    /// Looks along -Z.
    fn at(eye: Vec3) -> Walk {
        let c = Camera { target: eye - Vec3::Z * 5.0, yaw: 0.0, pitch: 0.0, dist: 5.0, radius: 3.0, ..Default::default() };
        Walk::begin(&c, ViewKind::Perspective, Settings::default())
    }
    const W: Held = Held { forward: true, back: false, left: false, right: false, up: false, down: false, local_up: false, local_down: false, fast: false, slow: false };
    const NO: Held = Held { forward: false, ..W };

    fn run(w: &mut Walk, secs: f32, fps: u32, h: &Held, world: &Boxes) {
        for _ in 0..(secs * fps as f32).round() as u32 {
            w.step(1.0 / fps as f32, h, world);
        }
    }
    fn near(a: Vec3, b: Vec3, tol: f32) {
        assert!((a - b).length() <= tol, "{a} is not {b}");
    }
    /// Standing at (0, 1.6, 0) with gravity.
    fn standing(world: &Boxes) -> Walk {
        let mut w = at(Vec3::new(0.0, 1.6, 0.0));
        w.toggle_gravity();
        w.step(1.0 / 60.0, &NO, world);
        assert!(w.grounded());
        w
    }

    #[test]
    fn defaults_are_blenders() {
        let s = Settings::default();
        assert_eq!((s.speed, s.factor, s.view_height, s.jump_height, s.teleport_time), (2.5, 5.0, 1.6, 0.4, 0.2));
        assert!(!at(Vec3::ZERO).gravity);
    }

    #[test]
    fn a_second_of_w_is_the_walk_speed() {
        for (h, want) in [(W, 2.5), (Held { fast: true, ..W }, 12.5), (Held { slow: true, ..W }, 0.5), (Held { fast: true, slow: true, ..W }, 2.5)] {
            let mut w = at(Vec3::Y);
            run(&mut w, 1.0, 60, &h, &empty());
            near(w.eye, Vec3::new(0.0, 1.0, -want), 1e-3);
        }
    }

    #[test]
    fn every_key_goes_its_own_way() {
        let go = |h: Held, yaw: f32, pitch: f32| {
            let mut w = at(Vec3::ZERO);
            (w.yaw, w.pitch) = (yaw, pitch);
            run(&mut w, 1.0, 50, &h, &empty());
            w.eye
        };
        near(go(Held { back: true, ..NO }, 0.0, 0.0), Vec3::Z * 2.5, 1e-3);
        near(go(Held { right: true, ..NO }, 0.0, 0.0), Vec3::X * 2.5, 1e-3);
        near(go(Held { left: true, ..NO }, 0.0, 0.0), Vec3::X * -2.5, 1e-3);
        // E / Q are the world's up and down however the view is tilted, R / F the view's
        near(go(Held { up: true, ..NO }, 1.0, 0.7), Vec3::Y * 2.5, 1e-3);
        near(go(Held { down: true, ..NO }, 1.0, 0.7), Vec3::Y * -2.5, 1e-3);
        let u = go(Held { local_up: true, ..NO }, 0.0, 0.5);
        near(u, Vec3::new(0.0, 0.5f32.cos(), -0.5f32.sin()) * 2.5, 1e-3);
        near(go(Held { local_down: true, ..NO }, 0.0, 0.5), -u, 1e-3);
        // two keys are not faster than one
        assert!((go(Held { right: true, ..W }, 0.3, 0.2).length() - 2.5).abs() < 1e-3);
    }

    #[test]
    fn flying_follows_the_view_and_walking_stays_level() {
        let mut w = at(Vec3::Y * 9.0);
        w.pitch = 0.5;
        run(&mut w, 1.0, 60, &W, &empty());
        near(w.eye, Vec3::new(0.0, 9.0 - 0.5f32.sin() * 2.5, -0.5f32.cos() * 2.5), 1e-3);
        let mut w = standing(&empty());
        w.pitch = 0.5;
        run(&mut w, 1.0, 60, &Held { up: true, local_up: true, ..W }, &empty());
        near(w.eye, Vec3::new(0.0, 1.6, -2.5), 1e-3);
    }

    #[test]
    fn wheel_steps() {
        let mut w = at(Vec3::ZERO);
        w.change_speed(1.0, false);
        assert!((w.set.speed - 2.75).abs() < 1e-4);
        w.change_speed(-1.0, false);
        assert!((w.set.speed - 2.5).abs() < 1e-4);
        w.change_speed(1.0, true);
        assert!((w.set.speed - 2.525).abs() < 1e-4);
        w.change_speed(1e9, false);
        assert_eq!(w.set.speed, SPEED.1);
        w.change_speed(-1e9, false);
        assert_eq!(w.set.speed, SPEED.0);
        w.change_speed(f32::NAN, false);
        assert_eq!(w.set.speed, SPEED.0);
        w.change_jump(1.0);
        assert!((w.set.jump_height - 0.5).abs() < 1e-5);
    }

    #[test]
    fn gravity_falls_to_the_view_height_and_can_be_switched_off() {
        let mut w = at(Vec3::Y * 6.5);
        run(&mut w, 1.0, 60, &NO, &empty());
        assert_eq!(w.eye.y, 6.5);
        w.toggle_gravity();
        // half a second: 9.81 / 8
        run(&mut w, 0.5, 60, &NO, &empty());
        assert!((w.eye.y - (6.5 - GRAVITY / 8.0)).abs() < 1e-3, "{}", w.eye.y);
        run(&mut w, 2.0, 60, &NO, &empty());
        assert_eq!((w.eye.y, w.grounded()), (1.6, true));
        w.toggle_gravity();
        run(&mut w, 1.0, 60, &Held { up: true, ..NO }, &empty());
        assert!((w.eye.y - 4.1).abs() < 1e-3);
        // too low: lifted to the view height
        let mut w = at(Vec3::Y * 0.3);
        w.toggle_gravity();
        w.step(1.0 / 60.0, &NO, &empty());
        assert_eq!(w.eye.y, 1.6);
    }

    #[test]
    fn lands_on_what_is_below_at_any_speed() {
        let thin = Boxes { floor: 0.0, boxes: vec![(Vec3::new(-1.0, 2.0, -1.0), Vec3::new(1.0, 2.001, 1.0))] };
        for fps in [10, 30, 144] {
            let mut w = at(Vec3::Y * 80.0);
            w.toggle_gravity();
            run(&mut w, 6.0, fps, &NO, &thin);
            assert!((w.eye.y - 3.601).abs() < 1e-4, "{fps}: {}", w.eye.y);
        }
    }

    #[test]
    fn a_jump_reaches_its_height() {
        let top = |hold: f32| {
            let mut w = standing(&empty());
            w.jump();
            let (mut top, mut t) = (0f32, 0.0);
            while !w.grounded() {
                w.step(1.0 / 240.0, &NO, &empty());
                t += 1.0 / 240.0;
                if t >= hold {
                    w.end_jump();
                }
                top = top.max(w.eye.y - 1.6);
            }
            assert_eq!(w.eye.y, 1.6);
            top
        };
        assert!((top(1.0) - 0.4).abs() < 1e-3, "{}", top(1.0));
        let (tap, half) = (top(0.0), top(0.1));
        assert!(tap > 0.05 && tap < half && half < 0.39, "{tap} {half}");
        // no jump without gravity, and none in the air
        let mut w = at(Vec3::Y);
        w.jump();
        w.step(0.1, &NO, &empty());
        assert_eq!(w.eye.y, 1.0);
        let mut w = standing(&empty());
        w.jump();
        w.step(0.1, &NO, &empty());
        let v = w.air;
        w.jump();
        assert_eq!(w.air, v);
    }

    #[test]
    fn up_a_step_and_off_an_edge() {
        let world = block();
        let mut w = standing(&world);
        // 2 m to the block, then on top of it
        run(&mut w, 1.2, 60, &W, &world);
        near(w.eye, Vec3::new(0.0, 2.6, -3.0), 1e-3);
        // 0.4 s to the edge, 0.45 s for 1 m of fall
        run(&mut w, 0.5, 60, &W, &world);
        assert!(!w.grounded() && w.eye.y < 2.6 && w.eye.y > 1.6, "{}", w.eye);
        run(&mut w, 0.7, 60, &W, &world);
        near(w.eye, Vec3::new(0.0, 1.6, -6.0), 1e-3);
        assert!(w.grounded());
    }

    #[test]
    fn teleport_keeps_the_view_height() {
        let world = block();
        // looking down at the top of the block
        let mut w = at(Vec3::new(0.0, 4.0, 0.0));
        w.pitch = std::f32::consts::FRAC_PI_4;
        assert!(w.teleport(&world));
        run(&mut w, 0.1, 60, &W, &world);
        near(w.eye, Vec3::new(0.0, 3.3, -1.5), 1e-2);
        run(&mut w, 0.1, 60, &NO, &world);
        near(w.eye, Vec3::new(0.0, 2.6, -3.0), 1e-3);
        // a wall: the same distance in front of it; with gravity one then stands on the ground
        let mut w = at(Vec3::new(0.5, 0.5, 9.0));
        assert!(w.teleport(&world));
        run(&mut w, 0.3, 60, &NO, &world);
        near(w.eye, Vec3::new(0.5, 0.5, -0.4), 1e-3);
        let mut w = standing(&world);
        w.eye = Vec3::new(0.5, 1.6, 9.0);
        w.pitch = 0.1;
        assert!(w.teleport(&world));
        assert!(!w.teleport(&world), "one at a time");
        run(&mut w, 1.0, 60, &NO, &world);
        near(w.eye, Vec3::new(0.5, 1.6, -0.4), 1e-3);
        assert!(w.gravity && w.grounded());
    }

    #[test]
    fn nothing_there_no_teleport() {
        let mut w = at(Vec3::Y);
        w.pitch = -0.5;
        assert!(!w.teleport(&block()));
        run(&mut w, 1.0, 60, &NO, &block());
        assert_eq!(w.eye, Vec3::Y);
    }

    fn text(c: &Camera) -> String {
        format!("{c:?}")
    }

    #[test]
    fn cancel_gives_the_exact_view_back() {
        let persp = Camera { target: Vec3::new(0.1, 0.7, -0.3), yaw: 0.7, pitch: 0.31, dist: 7.3, fov_y: 0.9, radius: 3.1, center: Vec3::Y, ..Default::default() };
        let user = Camera { ortho: true, ..persp };
        let mut all = vec![(persp, ViewKind::Perspective), (user, ViewKind::User)];
        all.extend(ViewKind::ALL.into_iter().filter(|k| k.basis().is_some()).map(|k| (Camera { ortho: true, basis: k.basis(), ..persp }, k)));
        for (c, k) in all {
            let mut w = Walk::begin(&c, k, Settings::default());
            w.look(300.0, -80.0);
            w.toggle_gravity();
            run(&mut w, 2.0, 60, &W, &block());
            assert_ne!(text(&w.camera()), text(&c));
            let (back, kind) = w.cancel();
            assert_eq!((text(&back), kind), (text(&c), k));
        }
    }

    #[test]
    fn an_orthographic_view_starts_in_perspective_the_same_way_round() {
        for k in ViewKind::ALL.into_iter().filter(|k| k.basis().is_some()) {
            let c = Camera { target: Vec3::new(0.2, 0.5, -1.0), ortho: true, basis: k.basis(), dist: 6.0, radius: 3.0, ..Default::default() };
            let p = Walk::begin(&c, k, Settings::default()).camera();
            assert!(!p.ortho && p.basis.is_none() && p.eye().is_finite(), "{k:?}");
            let ((r0, u0), (r1, u1)) = (c.right_up(), p.right_up());
            // the limit of Upfit's camera is 1.2 degrees short of straight down
            assert!(p.forward().dot(c.forward()) > 0.999 && r0.dot(r1) > 0.999 && u0.dot(u1) > 0.999, "{k:?}: {r0} {r1} {u0} {u1}");
            assert!((p.eye().distance(c.target) - 6.0).abs() < 1e-3, "{k:?}");
        }
    }

    #[test]
    fn confirm_keeps_eye_and_direction_and_turns_around_the_hit() {
        let world = block();
        let mut w = at(Vec3::new(0.0, 0.5, 1.0));
        w.look(10.0, 0.0);
        let c = w.confirm(&world);
        near(c.eye(), w.eye, 1e-4);
        near(c.forward(), w.forward(), 1e-6);
        assert!((c.target.z + 2.0).abs() < 1e-3 && !c.ortho, "{}", c.target);
        assert_eq!(c.fov_y, w.saved.fov_y);
        // into the empty sky, and away from the model
        w.look(1200.0, -2000.0);
        let c = w.confirm(&world);
        near(c.eye(), w.eye, 1e-4);
        assert!(c.dist > 0.0 && c.dist.is_finite());
    }

    #[test]
    fn looking_turns_on_the_spot_within_limits() {
        let mut w = at(Vec3::new(1.0, 2.0, 3.0));
        w.look(100.0, 0.0);
        assert!(w.forward().x > 0.2, "mouse right turns right: {}", w.forward());
        w.look(0.0, -100.0);
        assert!(w.forward().y > 0.2, "mouse up looks up: {}", w.forward());
        near(w.camera().eye(), Vec3::new(1.0, 2.0, 3.0), 1e-5);
        w.look(0.0, -1e6);
        assert_eq!(w.pitch, -LOOK_UP);
        w.look(0.0, 1e6);
        assert_eq!(w.pitch, LOOK_DOWN);
        // from Top: no further down, up again freely
        w.pitch = 1.55;
        w.look(0.0, 50.0);
        assert_eq!(w.pitch, 1.55);
        w.look(0.0, -10.0);
        assert!(w.pitch < 1.55 && w.pitch > LOOK_DOWN);
        w.look(1e7, 0.0);
        assert!(w.yaw.abs() <= std::f32::consts::PI + 1e-4);
    }

    #[test]
    fn the_same_path_at_any_frame_rate() {
        let world = block();
        let path = |fps: u32| {
            let mut w = at(Vec3::new(0.2, 5.0, 3.0));
            let mut out = vec![];
            run(&mut w, 0.5, fps, &Held { right: true, fast: true, ..W }, &world);
            out.push(w.eye);
            w.eye = Vec3::new(0.0, 4.0, 0.0);
            w.toggle_gravity();
            run(&mut w, 0.5, fps, &NO, &world);
            out.push(w.eye);
            run(&mut w, 1.5, fps, &W, &world);
            out.push(w.eye);
            w.jump();
            run(&mut w, 0.2, fps, &W, &world);
            out.push(w.eye);
            run(&mut w, 3.0, fps, &W, &world);
            out.push(w.eye);
            w.look(0.0, 300.0);
            w.teleport(&Boxes { floor: 0.0, boxes: vec![(Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 0.0, 50.0))] });
            run(&mut w, 1.0, fps, &NO, &world);
            out.push(w.eye);
            out
        };
        let want = path(1000);
        for fps in [30, 60, 144] {
            for (k, (a, b)) in path(fps).into_iter().zip(&want).enumerate() {
                assert!((a - *b).length() < 0.02, "{fps} fps, point {k}: {a} is not {b}");
            }
        }
    }

    #[test]
    fn a_stall_moves_no_more_than_one_long_frame() {
        let mut w = at(Vec3::ZERO);
        w.step(2.0, &W, &empty());
        assert!((w.eye.length() - 2.5 * MAX_STEP).abs() < 1e-4);
    }

    #[test]
    fn nothing_makes_it_not_a_number() {
        let all = Held { forward: true, back: true, left: true, right: true, up: true, down: true, local_up: true, local_down: true, fast: true, slow: true };
        for h in [NO, all] {
            for g in [false, true] {
                let mut w = at(Vec3::Y * 1.6);
                if g {
                    w.toggle_gravity();
                }
                w.look(0.0, 0.0);
                w.look(f32::NAN, 1.0);
                for dt in [0.0, -1.0, f32::NAN, f32::INFINITY, 0.016] {
                    w.step(dt, &h, &empty());
                }
                near(w.eye, Vec3::Y * 1.6, 1e-4);
                assert!(w.camera().view().is_finite() && w.confirm(&empty()).view().is_finite());
            }
        }
    }

    #[test]
    fn the_model_stays_between_the_clipping_planes() {
        for eye in [Vec3::ZERO, Vec3::Z * 3.5, Vec3::Z * 20.0, Vec3::Z * 200.0] {
            let c = Camera { center: Vec3::ZERO, ..at(eye).camera() };
            let mut w = at(eye);
            w.saved = c;
            let (n, f) = w.camera().near_far();
            let d = eye.length();
            assert!(f > d + 3.0, "{eye}: far {f}");
            assert!(n <= 0.011 || n < (d - 3.0) * 0.011, "{eye}: near {n}");
        }
    }
}
