//! Tests the `Runner` start-up and failure paths against a mock of the canvas-host C ABI.
//! The mock is linked into this test binary. It has no GL, so the running state, which
//! needs WebGL2, is covered by the browser example instead.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{LazyLock, Mutex, MutexGuard};

use canvas_host_egui::canvas_host::ffi;
use canvas_host_egui::{Canvas, Runner, WorkerConfig};

#[derive(Default)]
struct Mock {
    ready: bool,
    canvas_error: Option<CString>,
    destroyed: u32,
    /// WebGL2 context handle; 0 fails.
    webgl_handle: c_int,
}

static MOCK: LazyLock<Mutex<Mock>> = LazyLock::new(Default::default);
/// The mock is global: tests take this lock first and reset it.
static SERIAL: Mutex<()> = Mutex::new(());
static CANVAS: u8 = 0;

fn mock() -> MutexGuard<'static, Mock> {
    MOCK.lock().unwrap_or_else(|e| e.into_inner())
}

fn start() -> MutexGuard<'static, ()> {
    let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    *mock() = Mock::default();
    guard
}

#[no_mangle]
extern "C" fn canvas_host_worker_config_default() -> ffi::canvas_host_worker_config {
    ffi::canvas_host_worker_config {
        width: 900,
        height: 600,
        hidpi: 1,
        canvas_id: std::ptr::null(),
        global_name: std::ptr::null(),
        status_text: std::ptr::null(),
        hidden: 0,
    }
}

#[no_mangle]
extern "C" fn canvas_host_attach_worker(_: *const ffi::canvas_host_worker_config) -> *mut ffi::canvas_host_canvas {
    std::ptr::addr_of!(CANVAS).cast_mut().cast()
}

#[no_mangle]
extern "C" fn canvas_host_destroy(_: *mut ffi::canvas_host_canvas) {
    mock().destroyed += 1;
}

#[no_mangle]
extern "C" fn canvas_host_last_error() -> *const c_char {
    c"".as_ptr()
}

#[no_mangle]
extern "C" fn canvas_host_ready(_: *const ffi::canvas_host_canvas) -> c_int {
    mock().ready.into()
}

#[no_mangle]
extern "C" fn canvas_host_has_error(_: *const ffi::canvas_host_canvas) -> c_int {
    mock().canvas_error.is_some().into()
}

#[no_mangle]
extern "C" fn canvas_host_error(_: *const ffi::canvas_host_canvas) -> *const c_char {
    mock().canvas_error.as_ref().map_or(std::ptr::null(), |e| e.as_ptr())
}

#[no_mangle]
extern "C" fn canvas_host_create_webgl2_context(
    _: *mut ffi::canvas_host_canvas,
    _: c_int,
    _: c_int,
    _: c_int,
    _: c_int,
    _: c_int,
) -> c_int {
    mock().webgl_handle
}

#[no_mangle]
extern "C" fn canvas_host_destroy_webgl2_context(_: *mut ffi::canvas_host_canvas, _: c_int) {}

#[no_mangle]
extern "C" fn canvas_host_start_events(_: *mut ffi::canvas_host_canvas) -> c_int {
    1
}

#[no_mangle]
extern "C" fn canvas_host_poll_event(_: *mut ffi::canvas_host_canvas, _: *mut c_char, _: usize) -> c_int {
    0
}

#[no_mangle]
extern "C" fn canvas_host_pixel_width(_: *const ffi::canvas_host_canvas) -> c_int {
    640
}

#[no_mangle]
extern "C" fn canvas_host_pixel_height(_: *const ffi::canvas_host_canvas) -> c_int {
    420
}

#[no_mangle]
extern "C" fn canvas_host_device_pixel_ratio(_: *const ffi::canvas_host_canvas) -> f64 {
    1.0
}

#[no_mangle]
extern "C" fn emscripten_webgl_get_proc_address(_: *const c_char) -> *const c_void {
    std::ptr::null()
}

fn runner() -> Runner {
    Runner::new(Canvas::attach_worker(&WorkerConfig::default()).unwrap())
}

fn error_text(message: &CStr) -> Option<CString> {
    Some(message.to_owned())
}

#[test]
fn waits_until_the_browser_hands_over_the_canvas() {
    let _guard = start();
    let mut runner = runner();
    let mut ran = false;
    assert_eq!(runner.frame(|_| ran = true), Ok(()));
    assert!(!ran);
    assert!(runner.context().is_none());
    assert_eq!(mock().destroyed, 0);
}

#[test]
fn a_canvas_error_fails_the_runner_for_good() {
    let _guard = start();
    let mut runner = runner();
    mock().canvas_error = error_text(c"transfer failed");

    let mut ran = false;
    assert_eq!(runner.frame(|_| ran = true).unwrap_err().to_string(), "transfer failed");
    mock().ready = true;
    mock().canvas_error = None;
    assert!(
        runner.frame(|_| ran = true).is_err(),
        "a failed runner does not start later"
    );
    assert!(!ran);
}

#[test]
fn a_webgl2_failure_is_reported_and_releases_the_canvas() {
    let _guard = start();
    let mut runner = runner();
    {
        let mut mock = mock();
        mock.ready = true;
        mock.canvas_error = error_text(c"could not create a WebGL2 context");
    }
    let mut ran = false;
    let err = runner.frame(|_| ran = true).unwrap_err();
    assert_eq!(err.to_string(), "could not create a WebGL2 context");
    assert!(!ran);
    assert_eq!(mock().destroyed, 1, "the failed start drops the canvas");
    assert!(runner.frame(|_| ran = true).is_err());
}
