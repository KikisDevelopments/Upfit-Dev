//! The whole app without a window. A stand-in for `upfit.exe` in the UI suites: the same arguments, the
//! same `--ui-script`, log and `--window-shot`, drawn on the graphics card into a picture in memory. What needs a
//! real window is missing: the mouse pointer (its requests are printed), the focus, the size of the desktop.
//!
//! `scripts/ui/headless.sh` runs it: the arguments come from the file `UPFIT_HEADLESS_ARGS`, one per line.

use std::time::{Duration, Instant};

use clap::{parser::ValueSource, CommandFactory, FromArgMatches};
use eframe::egui::{self, Rect, Vec2, ViewportCommand};
use eframe::egui_wgpu::ScreenDescriptor;
use eframe::{wgpu, App};

fn parse(list: &str) -> crate::Args {
    // as `parse_args`
    let m = crate::Args::command().get_matches_from(std::iter::once("upfit").chain(list.lines()));
    let mut a = crate::Args::from_arg_matches(&m).unwrap_or_else(|e| e.exit());
    a.given = m.ids().map(|i| i.as_str().to_string()).filter(|i| m.try_contains_id(i).is_ok() && m.value_source(i) == Some(ValueSource::CommandLine)).collect();
    a
}

#[test]
#[ignore = "run by scripts/ui/headless.sh"]
fn headless_run() {
    let list = std::fs::read_to_string(std::env::var_os("UPFIT_HEADLESS_ARGS").expect("UPFIT_HEADLESS_ARGS")).unwrap();
    // no display to wait for; the app's clock runs 60 frames a second whatever a frame takes
    let args = crate::Args { no_vsync: true, ..parse(&list) };
    let (w, h) = args.size.split_once('x').and_then(|(a, b)| Some((a.parse::<u32>().ok()?, b.parse::<u32>().ok()?))).unwrap_or((1600, 960));
    let rs = crate::glass_test::render_state().expect("a graphics card");
    let ctx = egui::Context::default();
    let mut cc = eframe::CreationContext::_new_kittest(ctx.clone());
    cc.wgpu_render_state = Some(rs.clone());
    let mut app = crate::app::UpfitApp::new(&cc, args);
    let mut frame = eframe::Frame::_new_kittest();
    let begun = Instant::now();
    let mut close = false;
    for n in 0u64.. {
        assert!(begun.elapsed() < Duration::from_secs(280), "timed out");
        let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Default::default(), Vec2::new(w as f32, h as f32))), time: Some(n as f64 / 60.0), focused: true, max_texture_side: Some(8192), ..Default::default() };
        // as eframe: a close request is an event, and the window goes after a frame that did not object
        if std::mem::take(&mut close) {
            raw.viewports.entry(egui::ViewportId::ROOT).or_default().events.push(egui::ViewportEvent::Close);
        }
        app.raw_input_hook(&ctx, &mut raw);
        let mut going = raw.viewport().close_requested();
        let mut out = ctx.run_ui(raw, |ui| {
            app.logic(ui.ctx(), &mut frame);
            app.ui(ui, &mut frame);
        });
        for (id, d) in out.textures_delta.set.iter().flat_map(|(id, v)| v.iter().map(move |d| (id, d))) {
            rs.renderer.write().update_texture(&rs.device, &rs.queue, *id, d);
        }
        let commands = out.viewport_output.remove(&egui::ViewportId::ROOT).map(|v| v.commands).unwrap_or_default();
        let shapes = std::mem::take(&mut out.shapes);
        for c in commands {
            match c {
                ViewportCommand::Screenshot(give) => give.complete(std::sync::Arc::new(picture(&rs, ctx.tessellate(shapes.clone(), 1.0), w, h))),
                ViewportCommand::Close => close = true,
                ViewportCommand::CancelClose => {
                    println!("headless: frame {n}: the window stays");
                    going = false;
                }
                ViewportCommand::CursorPosition(_) | ViewportCommand::CursorGrab(_) | ViewportCommand::CursorVisible(_) => println!("headless: frame {n}: {c:?}"),
                _ => {}
            }
        }
        for id in &out.textures_delta.free {
            rs.renderer.write().free_texture(id);
        }
        if going {
            println!("headless: frame {n}: the window closes");
            app.on_exit();
            return;
        }
        // workers (loading, topology) need real time
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn picture(rs: &eframe::egui_wgpu::RenderState, jobs: Vec<egui::ClippedPrimitive>, w: u32, h: u32) -> egui::ColorImage {
    let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
    let tex = rs.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("headless"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: rs.target_format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    let screen = ScreenDescriptor { size_in_pixels: [w, h], pixels_per_point: 1.0 };
    let mut enc = rs.device.create_command_encoder(&Default::default());
    let mut r = rs.renderer.write();
    let more = r.update_buffers(&rs.device, &rs.queue, &mut enc, &jobs, &screen);
    let mut pass = enc
        .begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("headless"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: &view, resolve_target: None, depth_slice: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store: wgpu::StoreOp::Store } })],
            ..Default::default()
        })
        .forget_lifetime();
    r.render(&mut pass, &jobs, &screen);
    drop(pass);
    let row = (w * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buf = rs.device.create_buffer(&wgpu::BufferDescriptor { label: None, size: (row * h) as u64, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
    enc.copy_texture_to_buffer(tex.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } }, size);
    rs.queue.submit(more.into_iter().chain([enc.finish()]));
    buf.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
    rs.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buf.slice(..).get_mapped_range().unwrap();
    let bytes: Vec<u8> = data.chunks(row as usize).flat_map(|l| &l[..w as usize * 4]).copied().collect();
    egui::ColorImage::from_rgba_premultiplied([w as usize, h as usize], &bytes)
}
