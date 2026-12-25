//! The window's drawing surface could not be set up.
//!
//! egui-wgpu calls `Surface::configure` at start, after a resize and after a settings change. wgpu
//! waits for the graphics card to finish all work first; when that wait fails, or when new work was
//! submitted meanwhile, it reports a validation error, and without a handler wgpu panics. The old
//! surface stays as it was, so trying again is safe.
//!
//! [`install`] puts a handler on the device. [`tick`] runs at the start of every frame: after a
//! failure it waits a moment and asks eframe for a new set-up, at most [`WAITS_MS`] times, then the
//! program says what happened and ends. All other wgpu errors stay fatal, as before.
//!
//! The very first set-up happens inside eframe before the app gets the device. Nothing was sent to
//! the card at that point, so there is nothing to wait for; should it fail all the same,
//! [`panic_message`] shows the same text.

use eframe::egui;
use eframe::egui_wgpu::SurfaceConfig;
use eframe::wgpu;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Pause before each new try; 6.3 s in all.
const WAITS_MS: [u64; 6] = [100, 200, 400, 800, 1600, 3200];

const TITLE: &str = "Upfit cannot draw its window";
const TEXT: &str = "The graphics card did not answer in time, so Upfit cannot draw its window and has to close.\n\n\
Changes in a saved project are kept and come back when you open it again.\n\n\
Start Upfit again. If this keeps happening, restart the PC or update the graphics driver.";

static FAILED: AtomicBool = AtomicBool::new(false);
/// A failed set-up was not made good yet: errors of the frames in between belong to it.
static OPEN: AtomicBool = AtomicBool::new(false);
/// Scripted runs have nobody to press OK.
static QUIET: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
pub struct Guard {
    tries: usize,
    normal: Option<SurfaceConfig>,
    /// Test only: ask for a set-up in the first frame.
    provoke: bool,
}

#[derive(Debug, PartialEq)]
enum Next {
    Nothing,
    /// Wait this long, then set the surface up again.
    Retry(u64),
    Recovered(usize),
    GiveUp,
}

fn is_surface_error(text: &str) -> bool {
    text.contains("In Surface::configure") || text.contains("In Surface::get_current_texture")
}

/// What the frame after a set-up has to do.
fn next(tries: &mut usize, failed: bool) -> Next {
    if failed {
        let Some(ms) = WAITS_MS.get(*tries) else { return Next::GiveUp };
        *tries += 1;
        return Next::Retry(*ms);
    }
    match std::mem::take(tries) {
        0 => Next::Nothing,
        n => Next::Recovered(n),
    }
}

/// Any change makes egui-wgpu set the surface up again; the queue length is the harmless one.
fn other(c: SurfaceConfig) -> SurfaceConfig {
    SurfaceConfig { desired_maximum_frame_latency: Some(if c.desired_maximum_frame_latency == Some(1) { 2 } else { 1 }), ..c }
}

fn give_up() -> ! {
    log::error!("{TITLE}: {TEXT}");
    if !QUIET.load(Ordering::Relaxed) {
        rfd::MessageDialog::new().set_level(rfd::MessageLevel::Error).set_title(TITLE).set_description(TEXT).show();
    }
    std::process::exit(1)
}

/// For a failure before the app exists (see the module text). Call once, first thing in `main`.
pub fn panic_message(quiet: bool) {
    QUIET.store(quiet, Ordering::Relaxed);
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = info.payload().downcast_ref::<String>().map(String::as_str).unwrap_or_default();
        if is_surface_error(text) {
            log::error!("{text}");
            give_up();
        }
        before(info);
    }));
}

pub fn install(device: &wgpu::Device, queue: &wgpu::Queue) -> Guard {
    device.on_uncaptured_error(Arc::new(|e: wgpu::Error| {
        let text = e.to_string();
        if is_surface_error(&text) {
            log::warn!("the drawing surface could not be set up: {}", text.split_whitespace().collect::<Vec<_>>().join(" "));
            OPEN.store(true, Ordering::Relaxed);
            FAILED.store(true, Ordering::Relaxed);
        } else if OPEN.load(Ordering::Relaxed) {
            // a frame of the new size drawn on the old surface
            log::warn!("while the surface is not set up: {}", text.lines().next().unwrap_or_default());
            FAILED.store(true, Ordering::Relaxed);
        } else {
            panic!("wgpu error: {text}\n");
        }
    }));
    let busy = std::env::var("UPFIT_TEST_SURFACE_BUSY").ok().and_then(|v| v.parse().ok());
    if let Some(ms) = busy {
        keep_busy(device.clone(), queue.clone(), ms);
    }
    Guard { provoke: busy.is_some(), ..Default::default() }
}

/// Start of every frame, before anything is drawn.
pub fn tick(g: &mut Guard, ctx: &egui::Context, frame: &mut eframe::Frame) {
    let Some(now) = frame.wgpu_surface_config() else { return };
    let normal = *g.normal.get_or_insert(now);
    if std::mem::take(&mut g.provoke) {
        frame.set_wgpu_surface_config(other(now));
        ctx.request_repaint();
        return;
    }
    match next(&mut g.tries, FAILED.swap(false, Ordering::Relaxed)) {
        Next::Nothing => {
            if now != normal {
                frame.set_wgpu_surface_config(normal);
                ctx.request_repaint();
            }
        }
        Next::Retry(ms) => {
            log::warn!("surface set-up: try {} of {} in {ms} ms", g.tries, WAITS_MS.len());
            std::thread::sleep(Duration::from_millis(ms));
            frame.set_wgpu_surface_config(other(now));
            ctx.request_repaint();
        }
        Next::Recovered(n) => {
            OPEN.store(false, Ordering::Relaxed);
            log::warn!("surface set-up: worked at try {n}");
            ctx.request_repaint();
        }
        Next::GiveUp => give_up(),
    }
}

/// Test only (`UPFIT_TEST_SURFACE_BUSY=<ms>`, set by `scripts/ui/shots_117.sh`): a second thread keeps
/// the queue filled for that long, so wgpu itself raises the error of the failed start.
fn keep_busy(device: wgpu::Device, queue: wgpu::Queue, ms: u64) {
    const SIZE: u64 = 128 << 20;
    std::thread::spawn(move || {
        let buffer = |usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some("test_busy"), size: SIZE, usage, mapped_at_creation: false });
        let (a, b) = (buffer(wgpu::BufferUsages::COPY_SRC), buffer(wgpu::BufferUsages::COPY_DST));
        let work = || {
            let mut enc = device.create_command_encoder(&Default::default());
            for _ in 0..60 {
                enc.copy_buffer_to_buffer(&a, 0, &b, 0, SIZE);
            }
            queue.submit([enc.finish()])
        };
        let end = std::time::Instant::now() + Duration::from_millis(ms);
        // always at least one more in the queue than anybody waits for
        let mut waiting = std::collections::VecDeque::from([work(), work()]);
        while std::time::Instant::now() < end {
            waiting.push_back(work());
            let _ = device.poll(wgpu::PollType::Wait { submission_index: waiting.pop_front(), timeout: None });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_are_bounded_and_start_over_after_success() {
        let mut t = 0;
        assert_eq!(next(&mut t, false), Next::Nothing);
        for ms in WAITS_MS {
            assert_eq!(next(&mut t, true), Next::Retry(ms));
        }
        assert_eq!(next(&mut t, true), Next::GiveUp);
        assert_eq!(next(&mut t, false), Next::Recovered(WAITS_MS.len()));
        assert_eq!(next(&mut t, true), Next::Retry(WAITS_MS[0]));
    }

    #[test]
    fn only_surface_errors_are_retried() {
        assert!(is_surface_error("Validation Error\n\nCaused by:\n  In Surface::configure\n    Failed to wait for GPU to come idle before reconfiguring the Surface\n"));
        assert!(!is_surface_error("Validation Error\n\nCaused by:\n  In Device::create_shader_module\n"));
    }

    #[test]
    fn a_retry_always_changes_the_settings() {
        for l in [None, Some(1), Some(2)] {
            let c = SurfaceConfig { desired_maximum_frame_latency: l, ..SurfaceConfig::LOW_LATENCY };
            assert_ne!(other(c), c);
            assert_ne!(other(other(c)), other(c));
        }
    }
}
