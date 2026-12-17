//! egui in a [canvas-host](https://github.com/Alex-PLACET/canvas-host) canvas: an Emscripten
//! kernel in a JupyterLite notebook draws egui with `egui_glow` on a WebGL2 OffscreenCanvas
//! hosted by the kernel worker, and reads pointer and keyboard input from the page.
//!
//! The kernel must link canvas-host and be built with
//! `-sOFFSCREENCANVAS_SUPPORT=1 -sMAX_WEBGL_VERSION=2 -sFULL_ES3=1 -sGL_ENABLE_GET_PROC_ADDRESS=1`
//! and export `Module.GL`.
//!
//! [`Runner`] owns one canvas. Attach it, then call [`Runner::frame`] once per animation
//! frame from the kernel's event loop. It waits for the browser to hand over the canvas,
//! creates the GL context, and from then on runs your UI only when egui has a reason to
//! (input, a resize, or a repaint egui asked for), as eframe does.
//!
//! ```ignore
//! let canvas = canvas_host::Canvas::attach_worker(&Default::default())?;
//! let mut runner = canvas_host_egui::Runner::new(canvas);
//! // on every animation frame:
//! runner.frame(|ctx| {
//!     egui::CentralPanel::default().show(ctx, |ui| ui.label("Hello"));
//! })?;
//! ```

pub mod input;

use std::ffi::{c_char, c_void};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub use canvas_host;
pub use canvas_host::{Canvas, Error, WorkerConfig};
use canvas_host::{WebGl2Attributes, WebGl2Context};

extern "C" {
    fn emscripten_webgl_get_proc_address(name: *const c_char) -> *const c_void;
}

/// Runs egui on a canvas. After a [`Runner::frame`] error, drop the runner.
pub struct Runner {
    state: State,
}

enum State {
    /// Attached; the browser has not handed the canvas to the worker yet.
    Pending(Canvas),
    Running(Box<Running>),
    /// A frame failed.
    Failed,
}

struct Running {
    canvas: Canvas,
    gl_context: WebGl2Context,
    egui: egui::Context,
    painter: egui_glow::Painter,
    start: Instant,
    /// Backing-store size of the last frame, in pixels.
    size: (i32, i32),
    /// When egui wants the next frame; `None` waits for input.
    next_frame: Option<Instant>,
}

impl Runner {
    pub fn new(canvas: Canvas) -> Self {
        Self {
            state: State::Pending(canvas),
        }
    }

    /// The egui context, once the canvas is running; use it to request repaints or set
    /// options such as the zoom factor.
    pub fn context(&self) -> Option<&egui::Context> {
        match &self.state {
            State::Running(running) => Some(&running.egui),
            _ => None,
        }
    }

    /// One animation frame. Does nothing until the canvas is ready; then polls input and,
    /// when something changed, calls `run_ui` and paints.
    pub fn frame(&mut self, run_ui: impl FnMut(&egui::Context)) -> Result<(), Error> {
        if let State::Pending(canvas) = &self.state {
            if let Some(message) = canvas.error() {
                self.state = State::Failed;
                return Err(Error(message));
            }
            if !canvas.ready() {
                return Ok(());
            }
            let State::Pending(canvas) = std::mem::replace(&mut self.state, State::Failed) else {
                unreachable!()
            };
            self.state = State::Running(Box::new(Running::new(canvas)?));
        }
        match &mut self.state {
            State::Running(running) => {
                running.frame(run_ui);
                Ok(())
            }
            _ => Err(Error("the canvas failed earlier".into())),
        }
    }
}

impl Running {
    fn new(canvas: Canvas) -> Result<Self, Error> {
        let attributes = WebGl2Attributes {
            alpha: true,
            depth: true,
            stencil: true,
            antialias: false,
            // The canvas keeps its last image while egui has nothing new to draw.
            preserve_drawing_buffer: true,
        };
        let gl_context = canvas.create_webgl2_context(attributes)?;
        let painter = canvas.start_events().and_then(|()| {
            let gl = unsafe {
                glow::Context::from_loader_function_cstr(|name| emscripten_webgl_get_proc_address(name.as_ptr()))
            };
            egui_glow::Painter::new(Arc::new(gl), "", None, true).map_err(|err| Error(format!("egui_glow: {err}")))
        });
        match painter {
            Ok(painter) => Ok(Self {
                canvas,
                gl_context,
                egui: egui::Context::default(),
                painter,
                start: Instant::now(),
                size: (0, 0),
                next_frame: None,
            }),
            Err(err) => {
                canvas.destroy_webgl2_context(gl_context);
                Err(err)
            }
        }
    }

    fn frame(&mut self, run_ui: impl FnMut(&egui::Context)) {
        let size = self.canvas.pixel_size();
        if size.0 <= 0 || size.1 <= 0 {
            return;
        }
        // egui draws at its zoom factor times the native ratio given in `raw`.
        let native = self.canvas.device_pixel_ratio() as f32;
        let zoom = self.egui.zoom_factor();
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(size.0 as f32, size.1 as f32) / (native * zoom),
            )),
            time: Some(self.start.elapsed().as_secs_f64()),
            ..Default::default()
        };
        raw.viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(native);

        let mut buffer = [0u8; 4096];
        while let Some(line) = self.canvas.poll_event(&mut buffer) {
            input::apply_event(&mut raw, &line, zoom);
        }

        // Like eframe: run the UI only for input, a resize, or a frame egui asked for
        // (animations, `request_repaint`).
        let requested = self.next_frame.is_some_and(|at| Instant::now() >= at);
        if raw.events.is_empty() && size == self.size && !requested {
            return;
        }
        self.size = size;

        let output = self.egui.run(raw, run_ui);
        let delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |v| v.repaint_delay);
        self.next_frame = Instant::now().checked_add(delay);

        let size = [size.0 as u32, size.1 as u32];
        let clipped = self.egui.tessellate(output.shapes, output.pixels_per_point);
        self.painter.clear(size, [0.0; 4]);
        self.painter
            .paint_and_update_textures(size, output.pixels_per_point, &clipped, &output.textures_delta);
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.painter.destroy();
        self.canvas.destroy_webgl2_context(self.gl_context);
    }
}
