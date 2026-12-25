//! The 3D renderer, made when something first uses it. The start screen and Upfit Check
//! never do, so they open without its shaders and pipelines.

use std::cell::OnceCell;
use std::ops::{Deref, DerefMut};

use eframe::egui_wgpu::RenderState;

use super::ViewportRenderer;

pub struct Lazy {
    rs: RenderState,
    made: OnceCell<ViewportRenderer>,
}

impl Lazy {
    pub fn new(rs: RenderState) -> Self {
        Lazy { rs, made: OnceCell::new() }
    }

    pub fn is_made(&self) -> bool {
        self.made.get().is_some()
    }
}

impl Deref for Lazy {
    type Target = ViewportRenderer;
    fn deref(&self) -> &ViewportRenderer {
        self.made.get_or_init(|| ViewportRenderer::new(&self.rs))
    }
}

impl DerefMut for Lazy {
    fn deref_mut(&mut self) -> &mut ViewportRenderer {
        let _ = &**self;
        self.made.get_mut().expect("made in the line above")
    }
}
