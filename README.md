# canvas-host-egui

Run [egui](https://github.com/emilk/egui) in a [canvas-host](https://github.com/Alex-PLACET/canvas-host)
canvas: an Emscripten kernel in a JupyterLite notebook draws egui with
[`egui_glow`](https://crates.io/crates/egui_glow) on a WebGL2 OffscreenCanvas hosted by the kernel
worker, and reads pointer and keyboard input from the notebook page.

eframe's web backend targets `wasm32-unknown-unknown`; this crate is for `wasm32-emscripten`
programs, for example a Python extension (PyO3, maturin) loaded by xeus-python.

```rust
use canvas_host_egui::{Canvas, Runner, WorkerConfig};

let canvas = Canvas::attach_worker(&WorkerConfig {
    width: Some(640),
    height: Some(400),
    ..Default::default()
})?;
let mut runner = Runner::new(canvas);

// Attach and return: the browser hands the canvas to the worker only after the cell ends.
// Then, on every animation frame, from the kernel's event loop:
runner.frame(|ctx| {
    egui::CentralPanel::default().show(ctx, |ui| ui.label("Hello"));
})?;
```

`Runner::frame` waits until the canvas is ready, creates the WebGL2 context and the painter, and
afterwards runs your UI only on input, a resize, or a repaint egui requested. After an error, drop
the runner. `input::apply_event` translates one canvas-host event line into egui events and is
public for other backends.

## Kernel requirements

A xeus-python (or other Emscripten) kernel that

- links canvas-host (`canvas-host-static`), see the [`rust/`](https://github.com/Alex-PLACET/canvas-host/tree/master/rust)
  crate of canvas-host for the Rust side;
- is built with `-sOFFSCREENCANVAS_SUPPORT=1 -sMAX_WEBGL_VERSION=2 -sFULL_ES3=1
  -sGL_ENABLE_GET_PROC_ADDRESS=1` and exports `Module.GL`.

Check `canvas_host::is_available()` before attaching when the program can run in other kernels.

## Limits

- egui 0.31, the version pyegui uses.
- Keyboard input is key events and typed characters: no IME composition and no clipboard.
- No image loaders: the application installs egui's, and only byte-based ones work in the browser.

## Development

The `canvas-host` dependency is a git dependency pinned to a commit of the canvas-host repository
until that crate is published; bump the `rev` when its bindings change. `cargo test` runs the event translation tests and, against a mock of the canvas-host C ABI, the
`Runner` start-up and failure paths. The running state needs WebGL2, so it is only covered by a
browser run (pyegui in JupyterLite). CI also checks formatting, clippy, the minimum Rust version
(1.85) and `cargo check --target wasm32-unknown-emscripten`.

## License

BSD 3-Clause, see [LICENSE](LICENSE).
