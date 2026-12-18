//! Files opened from Finder or the Dock on macOS.
//!
//! Double-clicking a document, "Open With", or dropping files on the Dock icon doesn't put the
//! paths in `argv`: AppKit hands them to the application delegate as
//! `application:openURLs:`. winit 0.30 owns that delegate and doesn't implement the method, so
//! it is added at runtime to the class of whatever delegate `NSApp` has (found through the
//! application object, not by winit's private class name) and the paths go to a callback.

use std::ffi::{c_char, CStr, OsStr};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{msg_send, sel};
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

use editor_core::IpcOpenRequest;

use crate::ipc;

type Handler = Box<dyn FnMut(Vec<PathBuf>) + Send>;

static HANDLER: Mutex<Option<Handler>> = Mutex::new(None);

/// Send the paths of documents macOS asks us to open to `handler`. Call after the winit event
/// loop is built (that sets the app delegate) and before it runs: when the app is
/// launched to open a file, the call arrives while the app finishes launching.
pub fn install(handler: impl FnMut(Vec<PathBuf>) + Send + 'static) {
    if let Ok(mut h) = HANDLER.lock() {
        *h = Some(Box::new(handler));
    }
    let Some(cls) = app_delegate_class() else {
        eprintln!("subnotepad: no application delegate found; Finder file opening is disabled");
        return;
    };
    let sel = sel!(application:openURLs:);
    let imp: unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, *mut AnyObject) =
        open_urls;
    // SAFETY: the implementation matches the type encoding `v@:@@` (void return, self, _cmd,
    // NSApplication *, NSArray<NSURL *> *)
    let imp = unsafe {
        std::mem::transmute::<
            unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, *mut AnyObject),
            Imp,
        >(imp)
    };
    // SAFETY: `cls` is a registered class; `class_addMethod` only adds, it never replaces
    let added = unsafe {
        objc2::ffi::class_addMethod(
            (cls as *const AnyClass).cast_mut(),
            sel,
            imp,
            c"v@:@@".as_ptr(),
        )
    }
    .as_bool();
    if !added {
        // Already there: ours from an earlier call is fine; anything else means winit now
        // implements the method itself, and ours would never be called
        let ours = cls
            .instance_method(sel)
            .is_some_and(|m| m.implementation() as usize == imp as usize);
        if !ours {
            eprintln!(
                "subnotepad: the app delegate already handles application:openURLs:; \
                 Finder file opening goes to winit instead (check the winit upgrade)"
            );
        }
    }
}

/// The class of `NSApp.delegate`. winit sets its delegate while building the event loop, so
/// this finds it whatever winit names the class.
fn app_delegate_class() -> Option<&'static AnyClass> {
    let app_cls = AnyClass::get(c"NSApplication")?;
    // SAFETY: plain property getters, called on the main thread (where the event loop is
    // built); neither returns a retained object
    let app: *mut AnyObject = unsafe { msg_send![app_cls, sharedApplication] };
    let app = unsafe { app.as_ref() }?;
    let delegate: *mut AnyObject = unsafe { msg_send![app, delegate] };
    unsafe { delegate.as_ref() }.map(|d| d.class())
}

/// `-[NSApplicationDelegate application:openURLs:]`
unsafe extern "C-unwind" fn open_urls(
    _this: &AnyObject,
    _cmd: Sel,
    _app: *mut AnyObject,
    urls: *mut AnyObject,
) {
    // SAFETY: AppKit passes a valid NSArray of NSURL for the duration of the call
    let paths = unsafe { urls.as_ref() }
        .map(|urls| unsafe { file_paths(urls) })
        .unwrap_or_default();
    if paths.is_empty() {
        return;
    }
    if let Ok(mut h) = HANDLER.lock() {
        if let Some(h) = h.as_mut() {
            h(paths);
        }
    }
}

/// Local file paths of an `NSArray<NSURL *>`; other URL schemes are skipped.
///
/// # Safety
/// `urls` must be an NSArray whose elements are NSURL objects.
unsafe fn file_paths(urls: &AnyObject) -> Vec<PathBuf> {
    let count: usize = unsafe { msg_send![urls, count] };
    let mut paths = Vec::with_capacity(count);
    for i in 0..count {
        let url: *mut AnyObject = unsafe { msg_send![urls, objectAtIndex: i] };
        let Some(url) = (unsafe { url.as_ref() }) else {
            continue;
        };
        let is_file: bool = unsafe { msg_send![url, isFileURL] };
        if !is_file {
            continue;
        }
        // The path as the file system spells it (decomposed Unicode stays as-is)
        let repr: *const c_char = unsafe { msg_send![url, fileSystemRepresentation] };
        if repr.is_null() {
            continue;
        }
        let bytes = unsafe { CStr::from_ptr(repr) }.to_bytes();
        paths.push(PathBuf::from(OsStr::from_bytes(bytes)));
    }
    paths
}

/// Whether macOS (LaunchServices) started this process, e.g. from Finder or the Dock, rather
/// than a shell: such processes are children of launchd.
pub fn launched_by_launch_services() -> bool {
    std::os::unix::process::parent_id() == 1
}

/// The request that opens `paths` as tabs.
pub fn open_request(paths: Vec<PathBuf>) -> IpcOpenRequest {
    IpcOpenRequest {
        files: paths.into_iter().map(|p| (p, None, None)).collect(),
        stdin_bytes: None,
        wait: false,
    }
}

/// How long a relay waits for the launch's open-documents call before it just brings the
/// running window to the front.
const RELAY_WAIT: Duration = Duration::from_millis(750);

/// macOS started a second copy (e.g. the running window was started from a terminal outside
/// the app bundle, so LaunchServices doesn't know it): collect the files this launch was
/// asked to open, hand them to the running instance, and quit without a window or Dock icon.
pub fn relay_to_running_instance() {
    use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};

    let mut builder = EventLoop::<Vec<PathBuf>>::with_user_event();
    builder.with_activation_policy(ActivationPolicy::Prohibited);
    let Ok(event_loop) = builder.build() else {
        ipc::try_forward_to_running_instance(&open_request(Vec::new()));
        return;
    };
    let proxy = event_loop.create_proxy();
    install(move |paths| {
        let _ = proxy.send_event(paths);
    });
    let _ = event_loop.run_app(&mut Relay);
}

struct Relay;

impl ApplicationHandler<Vec<PathBuf>> for Relay {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        match cause {
            StartCause::Init => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + RELAY_WAIT));
            }
            // Launched without documents (e.g. the Dock icon): just raise the running window
            StartCause::ResumeTimeReached { .. } => {
                ipc::try_forward_to_running_instance(&open_request(Vec::new()));
                event_loop.exit();
            }
            _ => {}
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, paths: Vec<PathBuf>) {
        ipc::try_forward_to_running_instance(&open_request(paths));
        event_loop.exit();
    }

    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {}

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, _: WindowEvent) {}
}
