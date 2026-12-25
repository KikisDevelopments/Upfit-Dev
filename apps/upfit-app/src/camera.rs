//! Viewport camera: orbit perspective camera plus orthographic views.
//!
//! An orthographic camera keeps the same fields as the orbit camera: `target` is the point at
//! the centre of the view, `dist * tan(fov_y / 2)` is the half height of the visible area (so
//! zoom, pan, framing and "world units per pixel" share one formula), and the eye sits far
//! enough behind the target along the view direction that the whole scene is in front of it.
//! Fixed views (Front, Top, ...) carry their direction in `basis`; the free "User" ortho view
//! and the perspective camera use yaw / pitch.

use glam::{Mat4, Vec3};

#[derive(Clone, Copy, Debug)]
pub struct Camera {
    pub target: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub dist: f32,
    pub fov_y: f32,
    /// scene radius (drives near/far)
    pub radius: f32,
    /// orthographic projection
    pub ortho: bool,
    /// fixed view direction (forward, screen up) of Front / Top / ... views
    pub basis: Option<(Vec3, Vec3)>,
    /// scene centre (orthographic depth range)
    pub center: Vec3,
}

impl Default for Camera {
    fn default() -> Self {
        Self { target: Vec3::ZERO, yaw: 35f32.to_radians(), pitch: 20f32.to_radians(), dist: 5.0, fov_y: 40f32.to_radians(), radius: 1.0, ortho: false, basis: None, center: Vec3::ZERO }
    }
}

/// "Frame all" of perspective views fills the view (the ZModeler and Blender presets, whose
/// tools do so, and Upfit). The other presets keep the distance they always had.
static CLOSE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_close(on: bool) {
    CLOSE.store(on, std::sync::atomic::Ordering::Relaxed);
}

impl Camera {
    /// Unit direction the camera looks along.
    pub fn forward(&self) -> Vec3 {
        if let Some((f, _)) = self.basis {
            return f;
        }
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        -Vec3::new(cp * sy, sp, cp * cy)
    }
    fn up_hint(&self) -> Vec3 {
        self.basis.map(|b| b.1).unwrap_or(Vec3::Y)
    }
    /// Orthographic: how far behind the target the eye sits (everything stays in front).
    fn ortho_back(&self) -> f32 {
        self.radius * 3.0 + (self.target - self.center).length() + 0.5
    }
    pub fn eye(&self) -> Vec3 {
        if self.ortho {
            return self.target - self.forward() * self.ortho_back();
        }
        self.target - self.forward() * self.dist
    }
    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye(), self.target, self.up_hint())
    }
    /// Screen right / up in world space.
    pub fn right_up(&self) -> (Vec3, Vec3) {
        let v = self.view();
        (Vec3::new(v.x_axis.x, v.y_axis.x, v.z_axis.x), Vec3::new(v.x_axis.y, v.y_axis.y, v.z_axis.y))
    }
    pub fn near_far(&self) -> (f32, f32) {
        if self.ortho {
            let b = self.ortho_back();
            return ((b - (self.target - self.center).length() - self.radius * 1.5).max(0.01), b * 2.0);
        }
        let near = (self.dist * 0.01).max(self.radius * 1e-4);
        let far = self.dist + self.radius * 16.0;
        (near, far)
    }
    /// Orthographic half height of the visible area (world units).
    pub fn half_height(&self) -> f32 {
        self.dist * (self.fov_y * 0.5).tan()
    }
    pub fn proj(&self, aspect: f32) -> Mat4 {
        let (n, f) = self.near_far();
        if self.ortho {
            let hh = self.half_height();
            let hw = hh * aspect.max(0.01);
            return Mat4::orthographic_rh(-hw, hw, -hh, hh, n, f);
        }
        Mat4::perspective_rh(self.fov_y, aspect.max(0.01), n, f)
    }
    /// World units per screen point at view depth `depth` in a viewport `h` points high
    /// (orthographic views: the same everywhere).
    pub fn world_per_px(&self, depth: f32, h: f32) -> f32 {
        let d = if self.ortho { self.dist } else { depth };
        2.0 * d * (self.fov_y * 0.5).tan() / h.max(1.0)
    }
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        if self.basis.is_some() {
            // fixed orthographic views do not orbit
            return;
        }
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-1.55, 1.55);
    }
    /// Orbit; with a pivot the camera turns around that point instead of its own target
    /// ("orbit around the selection").
    pub fn orbit_about(&mut self, dx: f32, dy: f32, pivot: Option<Vec3>) {
        let frame = |c: &Camera| {
            let (r, u) = c.right_up();
            glam::Mat3::from_cols(r, u, -c.forward())
        };
        let a = frame(self);
        self.orbit(dx, dy);
        if let Some(p) = pivot {
            self.target = p + frame(self) * (a.transpose() * (self.target - p));
        }
    }
    /// Pan by a screen-space delta in points for a viewport `h` points high.
    pub fn pan(&mut self, dx: f32, dy: f32, h: f32) {
        let (right, up) = self.right_up();
        let k = 2.0 * self.dist * (self.fov_y * 0.5).tan() / h.max(1.0);
        self.target += (-right * dx + up * dy) * k;
    }
    fn zoom_limits(&self) -> (f32, f32) {
        if self.ortho {
            (self.radius * 0.0005, self.radius * 60.0)
        } else {
            (self.radius * 0.02, self.radius * 60.0)
        }
    }
    pub fn zoom(&mut self, steps: f32) {
        let (lo, hi) = self.zoom_limits();
        self.dist = (self.dist * (-steps * 0.0018).exp()).clamp(lo, hi);
    }
    /// Zoom keeping the world point under the cursor (normalised device coords) in place;
    /// perspective cameras zoom towards the target as before.
    pub fn zoom_at(&mut self, steps: f32, ndc_x: f32, ndc_y: f32, aspect: f32) {
        if !self.ortho {
            return self.zoom(steps);
        }
        let (right, up) = self.right_up();
        let (hh0, a) = (self.half_height(), aspect.max(0.01));
        let p = self.target + right * ndc_x * hh0 * a + up * ndc_y * hh0;
        self.zoom(steps);
        let hh1 = self.half_height();
        self.target = p - right * ndc_x * hh1 * a - up * ndc_y * hh1;
    }
    pub fn frame(&mut self, min: Vec3, max: Vec3, aspect: f32) {
        let c = (min + max) * 0.5;
        let r = ((max - min).length() * 0.5).max(1e-4);
        if self.ortho {
            // fit the box's projected extent with a margin that keeps the part clear of the
            // overlay toolbar (top) and view bar (bottom) when the pane is maximised
            let (right, up) = self.right_up();
            let (mut ex, mut ey) = (0f32, 0f32);
            for i in 0..8 {
                let p = Vec3::new(if i & 1 == 0 { min.x } else { max.x }, if i & 2 == 0 { min.y } else { max.y }, if i & 4 == 0 { min.z } else { max.z }) - c;
                ex = ex.max(p.dot(right).abs());
                ey = ey.max(p.dot(up).abs());
            }
            let half = (ey.max(ex / aspect.max(0.2)) * 1.35).max(1e-3);
            self.target = c;
            self.dist = half / (self.fov_y * 0.5).tan();
            return;
        }
        let hv = self.fov_y * 0.5;
        let hh = (hv.tan() * aspect.max(0.2)).atan();
        let half = hv.min(hh);
        self.target = c;
        self.dist = r / half.sin() * 0.92;
    }
    /// [`Camera::frame_in`] replaced an earlier `frame_tight` (split panes) and the
    /// loose maximised fit: one rule for every pane, clear of the overlays.
    /// Frame the box `min..max` into the unobstructed part of a pane: `size` = the
    /// pane image in points, `insets` = (left, top, right, bottom) points covered by overlays
    /// (toolbars over a maximised pane, the view bar, the read-outs). The box's centre lands on
    /// the centre of the free area and every corner stays inside it with `margin` (1.05 = 5 %).
    /// Orthographic views: exact; perspective: exact for the 8 corners (per-corner depth).
    pub fn frame_in(&mut self, min: Vec3, max: Vec3, size: [f32; 2], insets: [f32; 4], margin: f32) {
        self.frame_box(min, max, size, insets, margin, CLOSE.load(std::sync::atomic::Ordering::Relaxed));
    }
    /// `close`: the model fills the free area (else the older, more distant fit).
    fn frame_box(&mut self, min: Vec3, max: Vec3, size: [f32; 2], insets: [f32; 4], margin: f32, close: bool) {
        let (w, h) = (size[0].max(1.0), size[1].max(1.0));
        let aspect = w / h;
        // free area in normalised device coordinates (y up)
        let fr = |a: f32, len: f32| (a / len * 2.0).clamp(0.0, 1.6);
        let (sx0, sx1) = (-1.0 + fr(insets[0], w), 1.0 - fr(insets[2], w));
        let (sy0, sy1) = (-1.0 + fr(insets[3], h), 1.0 - fr(insets[1], h));
        let (sx0, sx1) = if sx1 - sx0 < 0.2 { (-1.0, 1.0) } else { (sx0, sx1) };
        let (sy0, sy1) = if sy1 - sy0 < 0.2 { (-1.0, 1.0) } else { (sy0, sy1) };
        let (hwx, hwy) = ((sx1 - sx0) * 0.5, (sy1 - sy0) * 0.5);
        let (scx, scy) = ((sx1 + sx0) * 0.5, (sy1 + sy0) * 0.5);
        let c = (min + max) * 0.5;
        let corners = |i: usize| Vec3::new(if i & 1 == 0 { min.x } else { max.x }, if i & 2 == 0 { min.y } else { max.y }, if i & 4 == 0 { min.z } else { max.z }) - c;
        let (right, up) = self.right_up();
        let tv = (self.fov_y * 0.5).tan();
        if self.ortho {
            let (mut ex, mut ey) = (0f32, 0f32);
            for i in 0..8 {
                let p = corners(i);
                ex = ex.max(p.dot(right).abs());
                ey = ey.max(p.dot(up).abs());
            }
            let hh = (ey / hwy).max(ex / (hwx * aspect)).max(1e-3) * margin;
            self.dist = hh / tv;
            self.target = c - right * scx * hh * aspect - up * scy * hh;
            return;
        }
        let th = tv * aspect;
        let back = -self.forward();
        let mut d = 1e-4f32;
        for i in 0..8 {
            let p = corners(i);
            let (pr, pu, zb) = (p.dot(right), p.dot(up), p.dot(back));
            d = d.max((pr / th + sx1 * zb) / hwx).max((-pr / th - sx0 * zb) / hwx);
            d = d.max((pu / tv + sy1 * zb) / hwy).max((-pu / tv - sy0 * zb) / hwy);
        }
        // a box behind the eye at this distance cannot be fitted: keep every corner in front
        for i in 0..8 {
            d = d.max(corners(i).dot(back) * 1.05);
        }
        let d = d * margin;
        self.dist = d;
        self.target = c - right * scx * th * d - up * scy * tv * d;
        // near corners reach further out than far ones, so that box sits off centre
        // and too small. Look at where the corners really land, centre them, go closer.
        for _ in 0..if close { 6 } else { 0 } {
            let eye = self.target + back * self.dist;
            let (mut x0, mut x1, mut y0, mut y1, mut near) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN, f32::MAX);
            for i in 0..8 {
                let q = corners(i) + c - eye;
                let z = -q.dot(back);
                near = near.min(z);
                let (x, y) = (q.dot(right) / (z.max(1e-4) * th), q.dot(up) / (z.max(1e-4) * tv));
                (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
            }
            let k = ((x1 - x0) / (2.0 * hwx)).max((y1 - y0) / (2.0 * hwy)) * margin;
            if near <= 1e-3 || !k.is_finite() || k <= 0.0 {
                break;
            }
            // the box's own middle sets how far a step on screen is in the world
            let mid = -(c - eye).dot(back);
            self.target += right * ((x0 + x1) * 0.5 - scx) * th * mid + up * ((y0 + y1) * 0.5 - scy) * tv * mid;
            // never closer than the nearest corner allows
            self.dist += (mid * (k - 1.0)).max(near * -0.6);
        }
    }
    /// World-space ray through normalised device coords (x,y in -1..1).
    pub fn ray(&self, ndc_x: f32, ndc_y: f32, aspect: f32) -> (Vec3, Vec3) {
        let inv = (self.proj(aspect) * self.view()).inverse();
        let a = inv.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
        let b = inv.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
        (a, (b - a).normalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn front() -> Camera {
        Camera { ortho: true, basis: Some((Vec3::Z, Vec3::Y)), radius: 3.0, dist: 4.0, ..Default::default() }
    }

    #[test]
    fn ortho_ray_is_parallel_and_hits_the_plane_point() {
        let c = front();
        let (o1, d1) = c.ray(0.0, 0.0, 1.5);
        let (o2, d2) = c.ray(0.5, -0.5, 1.5);
        assert!((d1 - Vec3::Z).length() < 1e-4 && (d2 - Vec3::Z).length() < 1e-4);
        // screen right of the Front view (camera at -Z looking +Z) is world -X
        let (right, up) = c.right_up();
        assert!((right + Vec3::X).length() < 1e-5 && (up - Vec3::Y).length() < 1e-5);
        let hh = c.half_height();
        let dx = (o2 - o1).dot(right);
        assert!((dx - 0.5 * hh * 1.5).abs() < 1e-3, "{dx}");
    }

    #[test]
    fn ortho_depth_range_holds_the_scene_at_any_zoom() {
        for dist in [0.002, 0.05, 1.0, 40.0] {
            let mut c = front();
            c.dist = dist;
            c.target = Vec3::new(0.3, 0.2, 1.0);
            let vp = c.proj(1.6) * c.view();
            for z in [-3.0f32, 0.0, 3.0] {
                let p = vp.project_point3(Vec3::new(0.3, 0.2, z));
                assert!(p.z > 0.0 && p.z < 1.0, "dist {dist} z {z} -> {}", p.z);
            }
        }
    }

    #[test]
    fn zoom_at_keeps_the_point_under_the_cursor() {
        let mut c = front();
        let (o0, _) = c.ray(0.6, 0.4, 1.6);
        c.zoom_at(300.0, 0.6, 0.4, 1.6);
        let (o1, _) = c.ray(0.6, 0.4, 1.6);
        let (r, u) = c.right_up();
        assert!(((o1 - o0).dot(r)).abs() < 1e-4 && ((o1 - o0).dot(u)).abs() < 1e-4);
    }

    #[test]
    fn fixed_views_do_not_orbit() {
        let mut c = front();
        let f0 = c.forward();
        c.orbit(50.0, 20.0);
        assert_eq!(c.forward(), f0);
    }

    #[test]
    fn frame_in_keeps_every_corner_in_the_free_area() {
        // maximised Front / Left / Top and a perspective pane, with a toolbar band on
        // top and read-outs at the bottom: every box corner lands inside the free area
        let (mn, mx) = (Vec3::new(-1.0, -0.2, -2.6), Vec3::new(1.0, 1.4, 2.4));
        let size = [1012.0f32, 605.0];
        let insets = [0.0f32, 140.0, 0.0, 64.0];
        let views = [Some((Vec3::Z, Vec3::Y)), Some((Vec3::X, Vec3::Y)), Some((-Vec3::Y, -Vec3::Z)), None];
        for b in views {
            let mut c = Camera { ortho: b.is_some(), basis: b, radius: 3.0, ..Default::default() };
            c.frame_box(mn, mx, size, insets, 1.05, true);
            let vp = c.proj(size[0] / size[1]) * c.view();
            let (mut lo, mut hi) = (glam::Vec2::splat(f32::MAX), glam::Vec2::splat(f32::MIN));
            for i in 0..8 {
                let p = Vec3::new(if i & 1 == 0 { mn.x } else { mx.x }, if i & 2 == 0 { mn.y } else { mx.y }, if i & 4 == 0 { mn.z } else { mx.z });
                let n = vp.project_point3(p);
                let s = glam::Vec2::new((n.x * 0.5 + 0.5) * size[0], (0.5 - n.y * 0.5) * size[1]);
                lo = lo.min(s);
                hi = hi.max(s);
            }
            assert!(lo.x >= -0.5 && hi.x <= size[0] + 0.5, "{b:?}: x {lo:?} {hi:?}");
            assert!(lo.y >= insets[1] - 0.5 && hi.y <= size[1] - insets[3] + 0.5, "{b:?}: y {lo:?} {hi:?}");
            // and it is a fit, not a tiny car: one side spans most of the free area (perspective:
            // the near corners touch first, the box is not centred on screen exactly)
            let fill = ((hi.x - lo.x) / size[0]).max((hi.y - lo.y) / (size[1] - insets[1] - insets[3]));
            let want = if b.is_some() { 0.9 } else { 0.7 };
            assert!(fill > want && fill <= 1.0, "{b:?}: fill {fill}");
        }
    }

    #[test]
    fn perspective_eye_unchanged() {
        let c = Camera { target: Vec3::new(1.0, 2.0, 3.0), ..Default::default() };
        let (sy, cy) = c.yaw.sin_cos();
        let (sp, cp) = c.pitch.sin_cos();
        let old = c.target + Vec3::new(cp * sy, sp, cp * cy) * c.dist;
        assert!((c.eye() - old).length() < 1e-5);
    }
}
