mod canvas;
mod ipc;
mod layout;
mod menu;
mod platform;
mod renderer;
#[cfg(target_os = "linux")]
mod system_theme;

use std::cell::Cell;
use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::num::NonZeroU32;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arboard::Clipboard;
use clap::Parser;
use editor_core::{
    config::{config_dir, user_keymap_path, user_settings_path},
    window_state::WindowState,
    AsyncEvent, AsyncSink, Command, ConfirmChoice, CursorMove, Document, EditorState, FindFocus,
    IpcOpenRequest, KeyStroke, PaletteAction, PaletteMode, Rgba, Selection, SelectionSet,
    UiRequest,
};
use notify::{Event, RecommendedWatcher, RecursiveMode, Watcher};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, UserAttentionType, Window, WindowId};

use crate::canvas::{Canvas, Rect, TextEngine};
use crate::ipc::{IpcServerGuard, PrimaryLock, Startup};
use crate::layout::{FindButtonId, StatusPillId, UiLayout};
use crate::menu::{
    build_menus, build_tab_context_menu, execute_menu_action, MenuAction, MenuEntry, MenuKey,
    MenuState,
};

const APP_TITLE: &str = concat!("subnotepad ", env!("CARGO_PKG_VERSION"));

/// 64×64 RGBA window icon, generated from the SVG by `make icons`.
const APP_ICON_RGBA: &[u8] = include_bytes!("icon-64.rgba");
const APP_ICON_SIZE: u32 = 64;
const _: () = assert!(APP_ICON_RGBA.len() == (APP_ICON_SIZE * APP_ICON_SIZE * 4) as usize);

/// Window icon for X11 / Windows. Wayland ignores it and resolves the icon
/// from the `.desktop` file matching the app id instead.
fn app_icon() -> Option<winit::window::Icon> {
    winit::window::Icon::from_rgba(APP_ICON_RGBA.to_vec(), APP_ICON_SIZE, APP_ICON_SIZE).ok()
}

/// Sets the Wayland app id / X11 WM_CLASS to `subnotepad` so desktops match the
/// window to `subnotepad.desktop` (and therefore to its icon).
#[cfg(unix)]
fn with_app_id(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    use winit::platform::wayland::WindowAttributesExtWayland;
    use winit::platform::x11::WindowAttributesExtX11;
    let attrs = WindowAttributesExtWayland::with_name(attrs, "subnotepad", "subnotepad");
    WindowAttributesExtX11::with_name(attrs, "subnotepad", "subnotepad")
}

#[cfg(not(unix))]
fn with_app_id(attrs: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    attrs
}

#[derive(Parser, Debug)]
#[command(
    name = "subnotepad",
    version,
    about = "Fast, lightweight Sublime/Notepad++ inspired editor in Rust"
)]
struct CliArgs {
    /// Open a new standalone window instead of reusing an existing subnotepad instance
    #[arg(short = 'n', long = "new-window")]
    new_window: bool,

    /// Wait for the opened tab(s) to be closed before returning (for $EDITOR / git commit)
    #[arg(short = 'w', long = "wait")]
    wait: bool,

    /// Files to open (supports file:line, file:line:col, and '-' to read from stdin)
    files: Vec<OsString>,
}

fn resolve_abs_path(p: PathBuf) -> PathBuf {
    if p.is_absolute() {
        p
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p
    }
}

fn parse_file_arg(raw: &OsStr) -> (PathBuf, Option<usize>, Option<usize>) {
    let whole = Path::new(raw);
    if !whole.exists() {
        // Try file:line:col, then file:line
        if let Some((rest, last)) = split_number(raw) {
            return match split_number(rest) {
                Some((file, line)) => (resolve_abs_path(file.into()), Some(line), Some(last)),
                None => (resolve_abs_path(rest.into()), Some(last), None),
            };
        }
    }
    (resolve_abs_path(whole.into()), None, None)
}

/// Split `name:12` into `name` and `12`.
fn split_number(raw: &OsStr) -> Option<(&OsStr, usize)> {
    let bytes = raw.as_bytes();
    let colon = bytes.iter().rposition(|&b| b == b':').filter(|&i| i > 0)?;
    let number = std::str::from_utf8(&bytes[colon + 1..]).ok()?;
    Some((OsStr::from_bytes(&bytes[..colon]), number.parse().ok()?))
}

/// The contents of `<(command)`, which the shell passes as the path of a pipe that exists only for
/// this process: a running window couldn't open it.
fn read_process_substitution(path: &Path) -> Option<std::io::Result<Vec<u8>>> {
    use std::os::unix::fs::FileTypeExt;
    let ours = path.starts_with("/dev/fd") || path.starts_with("/proc/self/fd");
    let is_pipe = std::fs::metadata(path).is_ok_and(|m| m.file_type().is_fifo());
    (ours && is_pipe).then(|| std::fs::read(path))
}

/// What the user chose in a native file dialog; no path when it was cancelled.
enum DialogResult {
    Open(Vec<PathBuf>),
    SaveAs { doc_id: u64, path: Option<PathBuf> },
}

enum AppEvent {
    ConfigChanged,
    Dialog(DialogResult),
    /// The desktop is dark or light, or no longer says.
    #[cfg(target_os = "linux")]
    SystemDark(Option<bool>),
    IpcOpen(IpcOpenRequest, Option<Arc<dyn Send + Sync>>),
    Async(AsyncEvent),
}

enum DragMode {
    None,
    TextSelection,
    ColumnSelection {
        anchor_line: usize,
        anchor_col: usize,
    },
    Scrollbar {
        grab_offset_y: f32,
    },
    TabReorder {
        from_idx: usize,
    },
}

/// Modifier keys held during a key press (`ctrl` is the primary command modifier:
/// Ctrl or Super).
#[derive(Clone, Copy)]
struct KeyMods {
    ctrl: bool,
    shift: bool,
    alt: bool,
}

/// A mouse button press at a window position.
#[derive(Clone, Copy)]
struct Click {
    button: MouseButton,
    x: f32,
    y: f32,
    mods: KeyMods,
}

struct EditorApp {
    state: EditorState,
    proxy: EventLoopProxy<AppEvent>,
    /// A native file dialog is open. It belongs to the window, which takes no input meanwhile.
    dialog_open: bool,
    /// The desktop is being asked for its light or dark setting.
    follows_desktop: bool,
    /// Size to remember, and what was last written of it.
    window_state: WindowState,
    saved_window_state: WindowState,
    window: Option<Rc<Window>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
    text_engine: TextEngine,
    menu_state: MenuState,
    layout: UiLayout,
    modifiers: ModifiersState,
    mouse_pos: (f32, f32),
    drag: DragMode,
    last_click_time: Instant,
    last_click_pos: (f32, f32),
    click_count: u8,
    caret_visible: bool,
    /// Something other than the caret blink changed since the last full render.
    frame_dirty: Cell<bool>,
    /// The pending redraw was requested only to blink the caret.
    blink_redraw: bool,
    /// The last full render with carets left out, and where its blinking carets go: a blink
    /// repaints from these instead of rendering the whole window again.
    base_frame: Vec<u32>,
    base_size: (u32, u32),
    blink_marks: Vec<(Rect, Rgba)>,
    /// Blink repaints presented as damage only since the last full present.
    damage_presents: u8,
    /// Text the input method is composing, and its cursor (a byte offset).
    preedit: String,
    preedit_cursor: Option<usize>,
    /// Where the focused input's caret is, and the last area reported to the input method.
    ime_spot: Option<Rect>,
    ime_area_sent: Option<Rect>,
    /// The window has keyboard focus; the caret only blinks (and wakes the loop) while it does.
    window_focused: bool,
    find_has_focus: bool,
    pending_scroll_to_cursor: bool,
    last_caret_toggle: Instant,
    last_ext_check: Instant,
    /// Last step of scrolling while a selection is dragged past the edge of the text.
    last_drag_scroll: Instant,
    /// Active document, its tab, number of tabs and window width the tab bar was scrolled for.
    shown_tab: Option<(u64, usize, usize, u32)>,
    clipboard: Option<Clipboard>,
    exit_when_waited_closed: bool,
    _ipc_guard: Option<IpcServerGuard>,
    _watcher: Option<RecommendedWatcher>,
}

impl EditorApp {
    fn new(
        initial_req: IpcOpenRequest,
        primary_lock: Option<PrimaryLock>,
        proxy: EventLoopProxy<AppEvent>,
    ) -> Self {
        let is_primary_instance = primary_lock.is_some();
        let has_cli_targets = !initial_req.files.is_empty();
        let cold_wait = initial_req.wait;
        // Non-blocking background load / save / search results wake the event loop via this sink
        let sink_proxy = std::sync::Mutex::new(proxy.clone());
        let async_sink: AsyncSink = Arc::new(move |ev| {
            if let Ok(p) = sink_proxy.lock() {
                let _ = p.send_event(AppEvent::Async(ev));
            }
        });
        let mut state = EditorState::new_with_sink(&[], is_primary_instance, Some(async_sink));
        state.persists_session = is_primary_instance;
        let initial_wait_tok: Option<Arc<dyn Send + Sync>> =
            if cold_wait { Some(Arc::new(())) } else { None };
        if !initial_req.files.is_empty() || initial_req.stdin_bytes.is_some() {
            state.apply_ipc_request_with_wait(initial_req, initial_wait_tok);
        } else if let Some(tok) = initial_wait_tok {
            state.attach_wait_token_to_active(tok);
        }

        // With nothing to wait for (the file couldn't be opened), stay open to show the error
        let exit_when_waited_closed = cold_wait && state.has_any_waited_tabs();

        let ipc_guard = primary_lock.map(|lock| {
            let ipc_proxy = proxy.clone();
            ipc::start_ipc_server(lock, move |req, wait_tok| {
                let _ = ipc_proxy.send_event(AppEvent::IpcOpen(req, wait_tok));
            })
        });

        // Watch config directory for live hot-reload
        let watcher_proxy = proxy.clone();
        let watcher = watch_config_files(
            &config_dir(),
            [user_settings_path(), user_keymap_path()],
            move || {
                let _ = watcher_proxy.send_event(AppEvent::ConfigChanged);
            },
        );

        let window_state = WindowState::load();
        let mut app = Self {
            state,
            proxy,
            dialog_open: false,
            follows_desktop: false,
            window_state,
            saved_window_state: window_state,
            window: None,
            surface: None,
            text_engine: TextEngine::new(),
            menu_state: MenuState::default(),
            layout: UiLayout::default(),
            modifiers: ModifiersState::empty(),
            mouse_pos: (0.0, 0.0),
            drag: DragMode::None,
            last_click_time: Instant::now(),
            last_click_pos: (0.0, 0.0),
            click_count: 0,
            caret_visible: true,
            frame_dirty: Cell::new(true),
            blink_redraw: false,
            base_frame: Vec::new(),
            base_size: (0, 0),
            blink_marks: Vec::new(),
            damage_presents: 0,
            preedit: String::new(),
            preedit_cursor: None,
            ime_spot: None,
            ime_area_sent: None,
            window_focused: true,
            find_has_focus: false,
            pending_scroll_to_cursor: has_cli_targets,
            last_caret_toggle: Instant::now(),
            last_ext_check: Instant::now(),
            last_drag_scroll: Instant::now(),
            shown_tab: None,
            clipboard: Clipboard::new().ok(),
            exit_when_waited_closed,
            _ipc_guard: ipc_guard,
            _watcher: watcher,
        };
        app.follow_desktop_theme();
        app
    }

    /// With the "Auto" theme, start asking the desktop whether it is dark.
    fn follow_desktop_theme(&mut self) {
        if self.follows_desktop || !self.state.follows_system_theme() {
            return;
        }
        self.follows_desktop = true;
        #[cfg(target_os = "linux")]
        {
            let proxy = self.proxy.clone();
            let dark = system_theme::follow(move |dark| {
                let _ = proxy.send_event(AppEvent::SystemDark(dark));
            });
            self.state.set_system_dark(dark);
        }
    }

    /// Remember the window's size when it changed since the last call.
    fn remember_window_state(&mut self) {
        let Some(ref win) = self.window else {
            return;
        };
        if win.is_minimized() == Some(true) {
            return;
        }
        self.window_state.maximized = win.is_maximized();
        if !self.window_state.maximized {
            let size = win.inner_size().to_logical::<f64>(win.scale_factor());
            if size.width > 0.0 && size.height > 0.0 {
                self.window_state.width = size.width;
                self.window_state.height = size.height;
            }
        }
        if self.window_state != self.saved_window_state {
            self.saved_window_state = self.window_state;
            if let Err(e) = self.window_state.save() {
                eprintln!("subnotepad: could not remember the window size: {e}");
            }
        }
    }

    fn check_auto_exit_after_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.exit_when_waited_closed
            && !self.state.has_any_waited_tabs()
            && !self.state.any_save_in_flight()
            && self.state.confirm_close.is_none()
            && self.state.can_exit_without_prompt()
        {
            self.save_session_and_exit(event_loop);
        }
    }

    /// Exit once the session is safely written. If writing fails, stay open; the next quit
    /// attempt prompts to save each unsaved file.
    fn save_session_and_exit(&mut self, event_loop: &ActiveEventLoop) {
        match self.state.save_session() {
            Err(e) if !self.state.can_exit_without_prompt() => {
                self.exit_when_waited_closed = false;
                self.state.set_status(e);
                self.request_redraw();
            }
            _ => {
                self.remember_window_state();
                event_loop.exit();
            }
        }
    }

    /// The remembered size, but not bigger than the biggest screen there is now.
    fn initial_size(&self, event_loop: &ActiveEventLoop) -> LogicalSize<f64> {
        let screens = event_loop.available_monitors().map(|m| {
            let size = m.size().to_logical::<f64>(m.scale_factor());
            (size.width, size.height)
        });
        let (w, h) = screens.fold((0.0, 0.0), |a: (f64, f64), b| (a.0.max(b.0), a.1.max(b.1)));
        let limit = |size: f64, screen: f64| if screen > 0.0 { size.min(screen) } else { size };
        LogicalSize::new(
            limit(self.window_state.width, w),
            limit(self.window_state.height, h),
        )
    }

    fn reset_caret_blink(&mut self) {
        self.caret_visible = true;
        self.last_caret_toggle = Instant::now();
    }

    fn update_title(&self) {
        if let Some(ref win) = self.window {
            let title = format_window_title(self.state.active_doc());
            win.set_title(&title);
        }
    }

    fn request_redraw(&self) {
        self.frame_dirty.set(true);
        if let Some(ref win) = self.window {
            win.request_redraw();
        }
    }

    /// A native file dialog that belongs to our window, so it opens on top of it with focus.
    fn file_dialog(&self) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new();
        match self.window {
            Some(ref win) => dialog.set_parent(win),
            None => dialog,
        }
    }

    /// Run a native file dialog without blocking the window, so that it keeps drawing and backing up
    /// unsaved text. The result arrives as `AppEvent::Dialog`.
    fn start_dialog(&mut self, show: impl FnOnce() -> DialogResult + Send + 'static) {
        self.dialog_open = true;
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            // Always answer, or the window would never take input again
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(show))
                .unwrap_or(DialogResult::Open(Vec::new()));
            let _ = proxy.send_event(AppEvent::Dialog(result));
        });
    }

    fn finish_dialog(&mut self, result: DialogResult, event_loop: &ActiveEventLoop) {
        self.dialog_open = false;
        match result {
            DialogResult::Open(files) => {
                self.state.cancel_pending_save_as();
                for f in files {
                    self.state.open_file(f);
                }
            }
            DialogResult::SaveAs {
                doc_id,
                path: Some(path),
            } => {
                let req = self.state.finish_save_as_for(doc_id, path);
                self.handle_ui_request(req, event_loop);
            }
            DialogResult::SaveAs { path: None, .. } => self.state.cancel_pending_save_as(),
        }
        self.update_title();
        self.check_auto_exit_after_wait(event_loop);
        self.request_redraw();
    }

    fn handle_ui_request(&mut self, req: UiRequest, event_loop: &ActiveEventLoop) {
        match req {
            UiRequest::None => {}
            UiRequest::OpenFileDialog | UiRequest::SaveAsDialog if self.dialog_open => {}
            UiRequest::OpenFileDialog => {
                let dialog = self.file_dialog();
                self.start_dialog(move || {
                    DialogResult::Open(dialog.pick_files().unwrap_or_default())
                });
            }
            UiRequest::SaveAsDialog => {
                let mut dlg = self.file_dialog();
                if let Some(ref p) = self.state.active_doc().file_path {
                    if let Some(parent) = p.parent() {
                        dlg = dlg.set_directory(parent);
                    }
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        dlg = dlg.set_file_name(name);
                    }
                }
                let doc_id = self.state.active_doc().id;
                self.start_dialog(move || DialogResult::SaveAs {
                    doc_id,
                    path: dlg.save_file(),
                });
            }
            UiRequest::CopyToClipboard(text) => {
                self.copy_to_clipboard(text);
            }
            UiRequest::CutToClipboard(text) => {
                if self.copy_to_clipboard(text) {
                    self.state.finish_cut();
                }
            }
            UiRequest::PasteFromClipboard => {
                match self.with_clipboard(|cb| cb.get_text()) {
                    // Empty, or not text (e.g. an image)
                    Err(arboard::Error::ContentNotAvailable) => {}
                    Err(e) => self.state.set_status(format!("Could not paste: {e}")),
                    Ok(text) => {
                        if self.state.palette.visible {
                            self.state.palette.input.insert(&text.replace('\n', " "));
                            self.state.rebuild_palette_items();
                        } else if self.state.find.visible && self.is_find_focused() {
                            self.state.find.active_input_mut().insert(&text);
                            self.state.find.invalidate();
                            self.state.refresh_find_matches();
                        } else {
                            self.state.active_doc_mut().paste_text(&text);
                            self.state.find.invalidate();
                            self.layout.ensure_cursor_visible(&mut self.state);
                        }
                    }
                }
            }
            UiRequest::OpenFolderInFileManager(dir) => {
                platform::open_in_file_manager(&dir);
            }
            UiRequest::Quit => self.save_session_and_exit(event_loop),
        }
    }

    /// Run `f` on the system clipboard, connecting to it first if that hasn't worked yet.
    fn with_clipboard<T>(
        &mut self,
        f: impl FnOnce(&mut Clipboard) -> Result<T, arboard::Error>,
    ) -> Result<T, arboard::Error> {
        if self.clipboard.is_none() {
            self.clipboard = Some(Clipboard::new()?);
        }
        match self.clipboard {
            Some(ref mut cb) => f(cb),
            None => Err(arboard::Error::ClipboardNotSupported),
        }
    }

    /// Returns whether it worked; if not, the status bar says why.
    fn copy_to_clipboard(&mut self, text: String) -> bool {
        match self.with_clipboard(|cb| cb.set_text(text)) {
            Ok(()) => true,
            Err(e) => {
                self.state.set_status(format!("Could not copy: {e}"));
                false
            }
        }
    }

    fn is_find_focused(&self) -> bool {
        self.state.find.visible && self.find_has_focus && !self.state.palette.visible
    }

    fn insert_palette_text(&mut self, t: &str) {
        if !t.chars().any(|c| c.is_control()) {
            self.state.palette.input.insert(t);
            self.state.rebuild_palette_items();
        }
    }

    fn insert_find_text(&mut self, t: &str) {
        if !t.chars().any(|c| c.is_control()) {
            self.state.find.active_input_mut().insert(t);
            self.state.find.invalidate();
            self.state.refresh_find_matches();
        }
    }

    fn insert_editor_text(&mut self, t: &str) {
        if !t.is_empty() && !t.chars().any(|c| c.is_control()) {
            self.state.type_text(t);
            self.state.find.invalidate();
        }
    }

    /// Input-method events: composed text goes wherever typed text would; the text still being
    /// composed is shown at the caret until it's committed or cancelled.
    fn handle_ime(&mut self, ime: Ime, event_loop: &ActiveEventLoop) {
        match ime {
            Ime::Preedit(text, cursor) => {
                self.preedit = text;
                self.preedit_cursor = cursor.map(|(start, _)| start);
            }
            Ime::Commit(text) => {
                self.preedit.clear();
                self.reset_caret_blink();
                if self.state.confirm_close.is_some() || self.menu_state.has_any_popup() {
                    // Nothing takes text there
                } else if self.state.palette.visible {
                    self.insert_palette_text(&text);
                } else if self.is_find_focused() {
                    self.insert_find_text(&text);
                } else {
                    self.insert_editor_text(&text);
                    self.layout.ensure_cursor_visible(&mut self.state);
                    self.update_title();
                    self.check_auto_exit_after_wait(event_loop);
                }
            }
            Ime::Enabled | Ime::Disabled => self.preedit.clear(),
        }
        self.request_redraw();
    }

    fn handle_key(&mut self, logical_key: &Key, text: Option<&str>, event_loop: &ActiveEventLoop) {
        self.reset_caret_blink();
        let mods = KeyMods {
            ctrl: platform::is_primary_modifier(self.modifiers),
            shift: self.modifiers.shift_key(),
            alt: self.modifiers.alt_key(),
        };
        // Only text that a key press really types reaches the buffer and inputs
        let text = platform::typed_text(self.modifiers, text);

        if self.menu_state.has_any_popup()
            && self.handle_menu_key(logical_key, text, mods, event_loop)
        {
            // Handled
        } else if self.state.confirm_close.is_some() {
            self.handle_confirm_key(logical_key, mods, event_loop);
        } else if self.state.palette.visible {
            self.handle_palette_key(logical_key, text, mods, event_loop);
        } else if self.handle_escape_key(logical_key, mods)
            || self.handle_keymap_key(logical_key, mods, event_loop)
            || self.handle_open_menu_key(logical_key, mods)
        {
            // Handled
        } else if self.is_find_focused() {
            self.handle_find_key(logical_key, text, mods, event_loop);
        } else {
            self.handle_editor_key(logical_key, text, mods, event_loop);
        }
    }

    /// An open menu: arrows/Tab move, Enter/Space choose, Escape and F10 close. Shortcuts close
    /// the menu and still run; any other key is swallowed, so that nothing reaches the document.
    /// Returns `true` when the key was consumed.
    fn handle_menu_key(
        &mut self,
        logical_key: &Key,
        text: Option<&str>,
        mods: KeyMods,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        let KeyMods { ctrl, shift, alt } = mods;
        self.request_redraw();
        if self.state.confirm_close.is_some() {
            // The prompt is on top and takes the key
            self.menu_state.close();
            return false;
        }
        let menu_key = match logical_key {
            Key::Named(NamedKey::Escape | NamedKey::F10 | NamedKey::ContextMenu) => {
                self.menu_state.close();
                return true;
            }
            _ if ctrl || alt => None,
            Key::Named(NamedKey::ArrowUp) => Some(MenuKey::Up),
            Key::Named(NamedKey::ArrowDown) => Some(MenuKey::Down),
            Key::Named(NamedKey::Tab) if shift => Some(MenuKey::Up),
            Key::Named(NamedKey::Tab) => Some(MenuKey::Down),
            Key::Named(NamedKey::ArrowLeft) => Some(MenuKey::Left),
            Key::Named(NamedKey::ArrowRight) => Some(MenuKey::Right),
            Key::Named(NamedKey::Home) => Some(MenuKey::Home),
            Key::Named(NamedKey::End) => Some(MenuKey::End),
            Key::Named(NamedKey::Enter | NamedKey::Space) => Some(MenuKey::Activate),
            _ => None,
        };
        if let Some(key) = menu_key {
            let menus = build_menus(&self.state);
            let context = match self.menu_state.tab_context {
                Some((idx, ..)) => build_tab_context_menu(&self.state, idx),
                None => Vec::new(),
            };
            let from_menu_bar = self.menu_state.is_open();
            if let Some(action) = self.menu_state.handle_key(key, &menus, &context) {
                self.run_menu_action(action, from_menu_bar, event_loop);
            }
            return true;
        }
        let is_shortcut = text.is_none()
            && key_to_stroke(logical_key, ctrl, alt, shift).is_some_and(|ks| {
                self.state.keymap.lookup_single(&ks).is_some()
                    || self.state.keymap.is_chord_prefix(&ks)
            });
        if is_shortcut {
            self.menu_state.close();
        }
        !is_shortcut
    }

    /// F10 opens the menu bar; Shift+F10 or the Menu key opens the active tab's context menu.
    /// Runs after the keymap, so user bindings for these keys win. Returns `true` if handled.
    fn handle_open_menu_key(&mut self, logical_key: &Key, mods: KeyMods) -> bool {
        if mods.ctrl || mods.alt {
            return false;
        }
        match logical_key {
            Key::Named(NamedKey::F10) if !mods.shift => self.menu_state.open_menu(0, Some(0)),
            Key::Named(NamedKey::F10 | NamedKey::ContextMenu) => {
                let active = self.state.active_tab;
                let view = self.layout.tabs_view;
                let x = self
                    .layout
                    .tab_rects
                    .iter()
                    .find(|&&(idx, ..)| idx == active)
                    .map_or(view.x, |&(_, r, _)| r.x.max(view.x));
                let y = self.layout.tab_bar.bottom();
                self.menu_state.open_tab_context(active, x, y, Some(0));
            }
            _ => return false,
        }
        self.request_redraw();
        true
    }

    /// Run a chosen menu entry; the menu is already closed.
    fn run_menu_action(
        &mut self,
        action: MenuAction,
        from_menu_bar: bool,
        event_loop: &ActiveEventLoop,
    ) {
        if matches!(
            action,
            MenuAction::Command(Command::OpenFind | Command::OpenReplace)
        ) {
            self.find_has_focus = true;
        }
        let req = execute_menu_action(&mut self.state, action);
        self.handle_ui_request(req, event_loop);
        if from_menu_bar {
            self.layout.ensure_cursor_visible(&mut self.state);
        }
        self.update_title();
        self.check_auto_exit_after_wait(event_loop);
        self.request_redraw();
    }

    /// Unsaved-changes prompt: arrows/Tab move between buttons, Enter/Space or a letter choose.
    fn handle_confirm_key(
        &mut self,
        logical_key: &Key,
        mods: KeyMods,
        event_loop: &ActiveEventLoop,
    ) {
        let KeyMods { ctrl, shift, alt } = mods;
        let mut choice = None;
        match logical_key {
            Key::Named(NamedKey::Escape) => choice = Some(ConfirmChoice::Cancel),
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(ref mut dlg) = self.state.confirm_close {
                    dlg.focus_next(true);
                }
            }
            Key::Named(key @ (NamedKey::ArrowRight | NamedKey::Tab)) => {
                if let Some(ref mut dlg) = self.state.confirm_close {
                    dlg.focus_next(shift && *key == NamedKey::Tab);
                }
            }
            Key::Named(NamedKey::Enter) | Key::Named(NamedKey::Space) => {
                if let Some(ref dlg) = self.state.confirm_close {
                    choice = dlg.buttons().get(dlg.selected_btn).map(|&(_, c)| c);
                }
            }
            Key::Character(c) if !ctrl && !alt => {
                if let Some(ref dlg) = self.state.confirm_close {
                    choice = dlg.choice_for_key(c);
                }
            }
            _ => {}
        }
        if let Some(ch) = choice {
            let req = self.state.resolve_confirm_close(ch);
            self.handle_ui_request(req, event_loop);
            self.update_title();
            self.check_auto_exit_after_wait(event_loop);
        }
        self.request_redraw();
    }

    /// Run the selected palette item, moving focus to the Find bar if that is what it opens.
    fn confirm_palette(&mut self) -> UiRequest {
        let palette = &self.state.palette;
        if palette.items.get(palette.selected).is_some_and(|item| {
            matches!(
                item.action,
                PaletteAction::RunCommand(Command::OpenFind | Command::OpenReplace)
            )
        }) {
            self.find_has_focus = true;
        }
        self.state.confirm_palette()
    }

    /// Command palette input and list navigation.
    fn handle_palette_key(
        &mut self,
        logical_key: &Key,
        text: Option<&str>,
        mods: KeyMods,
        event_loop: &ActiveEventLoop,
    ) {
        let KeyMods { ctrl, shift, .. } = mods;
        match logical_key {
            Key::Named(NamedKey::Escape) => {
                self.state.palette.visible = false;
            }
            Key::Named(NamedKey::Enter) => {
                let req = self.confirm_palette();
                self.handle_ui_request(req, event_loop);
                self.layout.ensure_cursor_visible(&mut self.state);
            }
            Key::Named(NamedKey::ArrowUp) => {
                if self.state.palette.selected > 0 {
                    self.state.palette.selected -= 1;
                    if self.state.palette.selected < self.state.palette.scroll {
                        self.state.palette.scroll = self.state.palette.selected;
                    }
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if self.state.palette.selected + 1 < self.state.palette.items.len() {
                    self.state.palette.selected += 1;
                    if self.state.palette.selected >= self.state.palette.scroll + 12 {
                        self.state.palette.scroll = self.state.palette.selected - 11;
                    }
                }
            }
            Key::Named(NamedKey::Backspace) => {
                self.state.palette.input.backspace();
                self.state.rebuild_palette_items();
            }
            Key::Named(NamedKey::Delete) => {
                self.state.palette.input.delete();
                self.state.rebuild_palette_items();
            }
            Key::Named(NamedKey::ArrowLeft) => self.state.palette.input.move_left(shift),
            Key::Named(NamedKey::ArrowRight) => self.state.palette.input.move_right(shift),
            Key::Named(NamedKey::Home) => self.state.palette.input.move_home(shift),
            Key::Named(NamedKey::End) => self.state.palette.input.move_end(shift),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("a") => {
                self.state.palette.input.select_all();
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("v") => {
                self.handle_ui_request(UiRequest::PasteFromClipboard, event_loop);
            }
            _ => {
                if let Some(t) = text {
                    self.insert_palette_text(t);
                }
            }
        }
        self.update_title();
        self.request_redraw();
    }

    /// Escape closes the Find bar or collapses multiple cursors before the keymap sees it
    /// (where Escape may be bound to something else). Returns `true` if handled.
    fn handle_escape_key(&mut self, logical_key: &Key, mods: KeyMods) -> bool {
        if !mods.ctrl
            && !mods.alt
            && !mods.shift
            && matches!(logical_key, Key::Named(NamedKey::Escape))
        {
            if self.state.find.visible {
                self.state.find.visible = false;
                self.find_has_focus = false;
                self.request_redraw();
                return true;
            }
            if self.state.active_doc().selections.is_multi() {
                self.state.active_doc_mut().selections.collapse_to_primary();
                self.request_redraw();
                return true;
            }
        }
        false
    }

    /// Keymap bindings, including two-key chords. Returns `true` if the key ran a command.
    fn handle_keymap_key(
        &mut self,
        logical_key: &Key,
        mods: KeyMods,
        event_loop: &ActiveEventLoop,
    ) -> bool {
        let KeyMods { ctrl, shift, alt } = mods;
        if let Some(ks) = key_to_stroke(logical_key, ctrl, alt, shift) {
            if let Some(first) = self.state.pending_chord.take() {
                if let Some(cmd) = self.state.keymap.lookup_chord(&first, &ks) {
                    let req = self.state.execute_command(cmd);
                    if matches!(cmd, Command::OpenFind | Command::OpenReplace) {
                        self.find_has_focus = true;
                    }
                    self.handle_ui_request(req, event_loop);
                    self.layout.ensure_cursor_visible(&mut self.state);
                    self.update_title();
                    self.request_redraw();
                    return true;
                }
            }
            if self.state.keymap.is_chord_prefix(&ks) {
                self.state.pending_chord = Some(ks);
                self.state.set_status("Chord prefix active...");
                self.request_redraw();
                return true;
            }
            if let Some(cmd) = self.state.keymap.lookup_single(&ks) {
                // Allow Ctrl+A / Ctrl+C / Ctrl+V / Ctrl+X inside Find panel inputs
                let allow_in_find = matches!(
                    cmd,
                    Command::Copy | Command::Cut | Command::Paste | Command::SelectAll
                );
                if !(self.is_find_focused() && allow_in_find) {
                    let req = self.state.execute_command(cmd);
                    if matches!(cmd, Command::OpenFind | Command::OpenReplace) {
                        self.find_has_focus = true;
                    }
                    self.handle_ui_request(req, event_loop);
                    if !matches!(
                        cmd,
                        Command::OpenFind
                            | Command::OpenReplace
                            | Command::OpenCommandPalette
                            | Command::OpenGoToLine
                            | Command::ToggleOverwrite
                    ) {
                        self.layout.ensure_cursor_visible(&mut self.state);
                    }
                    self.update_title();
                    self.check_auto_exit_after_wait(event_loop);
                    self.request_redraw();
                    return true;
                }
            }
        }
        false
    }

    /// Find / Replace inputs: editing, history, and Enter variants (next, replace, find all).
    fn handle_find_key(
        &mut self,
        logical_key: &Key,
        text: Option<&str>,
        mods: KeyMods,
        event_loop: &ActiveEventLoop,
    ) {
        let KeyMods { ctrl, shift, alt } = mods;
        // Alt+R/C/W toggle options
        if alt && !shift && !ctrl {
            if let Some(id) = find_toggle_for_key(logical_key) {
                self.toggle_find_option(id);
                self.request_redraw();
                return;
            }
        }
        match logical_key {
            Key::Named(NamedKey::Escape) => {
                self.state.find.visible = false;
                self.find_has_focus = false;
            }
            Key::Named(NamedKey::Tab) => {
                if self.state.find.show_replace {
                    self.state.find.focus = match self.state.find.focus {
                        FindFocus::FindInput => FindFocus::ReplaceInput,
                        FindFocus::ReplaceInput => FindFocus::FindInput,
                    };
                }
            }
            Key::Named(NamedKey::Enter) => {
                if shift && !ctrl && !alt {
                    // Shift+Enter inserts a literal newline in multi-line Find/Replace,
                    // OR if Find input is focused and empty/non-newline mode?
                    // Sublime uses Ctrl+Enter for newline and Shift+Enter for Find Prev,
                    // AND user asked for Shift+Enter newline; let's support Shift+Enter for newline
                    // and Shift+F3 / Prev button for Find Prev!
                    self.state.find.active_input_mut().insert("\n");
                    self.state.find.invalidate();
                    self.state.refresh_find_matches();
                } else if alt && !ctrl {
                    // Alt+Enter = Find All (multi-cursor!)
                    self.state.find_all_to_cursors();
                    self.layout.ensure_cursor_visible(&mut self.state);
                } else if self.state.find.focus == FindFocus::ReplaceInput {
                    self.state.replace_one();
                    self.layout.ensure_cursor_visible(&mut self.state);
                } else {
                    self.state.find_next();
                    self.layout.ensure_cursor_visible(&mut self.state);
                }
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.state.find.history_up();
                self.state.find.invalidate();
                self.state.refresh_find_matches();
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.state.find.history_down();
                self.state.find.invalidate();
                self.state.refresh_find_matches();
            }
            Key::Named(NamedKey::Backspace) => {
                self.state.find.active_input_mut().backspace();
                self.state.find.invalidate();
                self.state.refresh_find_matches();
            }
            Key::Named(NamedKey::Delete) => {
                self.state.find.active_input_mut().delete();
                self.state.find.invalidate();
                self.state.refresh_find_matches();
            }
            Key::Named(NamedKey::ArrowLeft) => {
                self.state.find.active_input_mut().move_left(shift);
            }
            Key::Named(NamedKey::ArrowRight) => {
                self.state.find.active_input_mut().move_right(shift);
            }
            Key::Named(NamedKey::Home) => self.state.find.active_input_mut().move_home(shift),
            Key::Named(NamedKey::End) => self.state.find.active_input_mut().move_end(shift),
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("a") => {
                self.state.find.active_input_mut().select_all();
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("c") => {
                let s = self.state.find.active_input_mut().selected_text();
                if !s.is_empty() {
                    self.handle_ui_request(UiRequest::CopyToClipboard(s), event_loop);
                }
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("x") => {
                let s = self.state.find.active_input_mut().selected_text();
                if !s.is_empty() && self.copy_to_clipboard(s) {
                    self.state.find.active_input_mut().insert("");
                    self.state.find.invalidate();
                    self.state.refresh_find_matches();
                }
            }
            Key::Character(c) if ctrl && c.eq_ignore_ascii_case("v") => {
                self.handle_ui_request(UiRequest::PasteFromClipboard, event_loop);
            }
            _ => {
                if let Some(t) = text {
                    self.insert_find_text(t);
                }
            }
        }
        self.request_redraw();
    }

    /// Editing and cursor movement in the document.
    fn handle_editor_key(
        &mut self,
        logical_key: &Key,
        text: Option<&str>,
        mods: KeyMods,
        event_loop: &ActiveEventLoop,
    ) {
        let KeyMods { ctrl, shift, alt } = mods;
        let page_lines = self.layout.visible_lines_count().saturating_sub(2).max(5);
        match logical_key {
            Key::Named(NamedKey::Escape) => {
                if self.state.active_doc().selections.is_multi() {
                    self.state.active_doc_mut().selections.collapse_to_primary();
                } else if self.state.find.visible {
                    self.state.find.visible = false;
                    self.find_has_focus = false;
                } else {
                    self.state.active_doc_mut().selections.collapse_to_primary();
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if alt && shift {
                    self.extend_column_cursor(0, -1);
                } else {
                    self.state.move_cursors(CursorMove::Left, shift, ctrl);
                }
            }
            Key::Named(NamedKey::ArrowRight) => {
                if alt && shift {
                    self.extend_column_cursor(0, 1);
                } else {
                    self.state.move_cursors(CursorMove::Right, shift, ctrl);
                }
            }
            Key::Named(NamedKey::ArrowUp) => {
                if alt && shift {
                    self.extend_column_cursor(-1, 0);
                } else {
                    self.state.move_cursors(CursorMove::Up, shift, false);
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if alt && shift {
                    self.extend_column_cursor(1, 0);
                } else {
                    self.state.move_cursors(CursorMove::Down, shift, false);
                }
            }
            Key::Named(NamedKey::Home) => {
                let dir = if ctrl {
                    CursorMove::DocStart
                } else {
                    CursorMove::Home
                };
                self.state.move_cursors(dir, shift, false);
            }
            Key::Named(NamedKey::End) => {
                let dir = if ctrl {
                    CursorMove::DocEnd
                } else {
                    CursorMove::End
                };
                self.state.move_cursors(dir, shift, false);
            }
            Key::Named(NamedKey::PageUp) => {
                self.state
                    .move_cursors(CursorMove::PageUp(page_lines), shift, false);
            }
            Key::Named(NamedKey::PageDown) => {
                self.state
                    .move_cursors(CursorMove::PageDown(page_lines), shift, false);
            }
            Key::Named(NamedKey::Backspace) => {
                self.state.active_doc_mut().backspace(ctrl);
                self.state.find.invalidate();
            }
            Key::Named(NamedKey::Delete) => {
                self.state.active_doc_mut().delete_forward(ctrl);
                self.state.find.invalidate();
            }
            Key::Named(NamedKey::Enter) => {
                let auto = self.state.settings.auto_indent;
                self.state.active_doc_mut().insert_newline(auto);
                self.state.find.invalidate();
            }
            Key::Named(NamedKey::Tab) => {
                if shift {
                    self.state.active_doc_mut().unindent_lines();
                } else {
                    self.state.active_doc_mut().insert_tab();
                }
                self.state.find.invalidate();
            }
            _ => {
                if let Some(t) = text {
                    self.insert_editor_text(t);
                }
            }
        }

        self.layout.ensure_cursor_visible(&mut self.state);
        self.update_title();
        self.check_auto_exit_after_wait(event_loop);
        self.request_redraw();
    }

    fn extend_column_cursor(&mut self, dline: isize, dcol: isize) {
        let doc = self.state.active_doc_mut();
        let first = doc
            .selections
            .selections()
            .first()
            .copied()
            .unwrap_or(Selection::caret(0));
        let last = doc.selections.primary();
        let (a_line, a_col) = doc.buffer.char_to_line_col(first.anchor);
        let (h_line, h_col) = doc.buffer.char_to_line_col(last.head);
        let new_line = (h_line as isize + dline)
            .clamp(0, doc.buffer.len_lines().saturating_sub(1) as isize)
            as usize;
        let new_col = (h_col as isize + dcol).max(0) as usize;
        doc.selections = SelectionSet::rectangular(&doc.buffer, a_line, a_col, new_line, new_col);
    }

    fn handle_mouse_press(&mut self, button: MouseButton, event_loop: &ActiveEventLoop) {
        self.reset_caret_blink();
        let click = Click {
            button,
            x: self.mouse_pos.0,
            y: self.mouse_pos.1,
            mods: KeyMods {
                ctrl: platform::is_primary_modifier(self.modifiers),
                shift: self.modifiers.shift_key(),
                alt: self.modifiers.alt_key(),
            },
        };
        // Overlays first, then regions from top to bottom; the first that consumes the click wins
        let _ = self.click_confirm_dialog(click, event_loop)
            || self.click_tab_context_menu(click, event_loop)
            || self.click_open_menu(click, event_loop)
            || self.click_menu_bar(click)
            || self.click_palette(click, event_loop)
            || self.click_tab_bar(click, event_loop)
            || self.click_status_bar(click)
            || self.click_find_panel(click)
            || self.click_scrollbar(click)
            || self.click_editor(click);
    }

    /// Unsaved-changes prompt: its buttons; any other click is swallowed.
    /// Returns `true` when the click was consumed.
    fn click_confirm_dialog(&mut self, click: Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            button,
            x: mx,
            y: my,
            ..
        } = click;
        let Some(ref dlg) = self.state.confirm_close else {
            return false;
        };
        let buttons = dlg.buttons();
        if button == MouseButton::Left {
            for (&rect, &(_, choice)) in self.layout.confirm_buttons.iter().zip(buttons) {
                if rect.contains(mx, my) {
                    let req = self.state.resolve_confirm_close(choice);
                    self.handle_ui_request(req, event_loop);
                    self.update_title();
                    self.check_auto_exit_after_wait(event_loop);
                    self.request_redraw();
                    return true;
                }
            }
            if !self.layout.confirm_box.contains(mx, my) {
                let req = self.state.resolve_confirm_close(ConfirmChoice::Cancel);
                self.handle_ui_request(req, event_loop);
                self.request_redraw();
            }
        }
        true
    }

    /// Right-click tab menu: run an entry, or close the menu.
    /// Returns `true` when the click was consumed.
    fn click_tab_context_menu(&mut self, click: Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            button,
            x: mx,
            y: my,
            ..
        } = click;
        if self.menu_state.tab_context.is_none() {
            return false;
        }
        if button == MouseButton::Left && self.layout.tab_ctx_dropdown.contains(mx, my) {
            for &(i, rect) in &self.layout.tab_ctx_item_rects {
                if rect.contains(mx, my) {
                    if let Some(MenuEntry::Action { action, .. }) =
                        self.layout.tab_ctx_entries.get(i).cloned()
                    {
                        self.menu_state.close();
                        self.run_menu_action(action, false, event_loop);
                    }
                    return true;
                }
            }
            return true;
        }
        self.menu_state.close();
        if button != MouseButton::Right {
            self.request_redraw();
            return true;
        }
        false
    }

    /// An open menu bar dropdown or submenu: run an entry, or close the menu.
    /// Returns `true` when the click was consumed.
    fn click_open_menu(&mut self, click: Click, event_loop: &ActiveEventLoop) -> bool {
        let Click { x: mx, y: my, .. } = click;
        if !self.menu_state.is_open() {
            return false;
        }
        // Check cascading submenu items first
        if let (Some(top_idx), Some(sub_idx)) =
            (self.menu_state.open_top, self.menu_state.open_submenu)
        {
            if self.layout.submenu_dropdown.contains(mx, my) {
                for &(si, rect) in &self.layout.submenu_item_rects {
                    if rect.contains(mx, my) {
                        let chosen = self
                            .layout
                            .menus
                            .get(top_idx)
                            .and_then(|t| t.items.get(sub_idx))
                            .and_then(|e| match e {
                                MenuEntry::Submenu { items, .. } => items.get(si),
                                _ => None,
                            })
                            .and_then(|e| match e {
                                MenuEntry::Action { action, .. } => Some(action.clone()),
                                _ => None,
                            });
                        if let Some(action) = chosen {
                            self.menu_state.close();
                            self.run_menu_action(action, true, event_loop);
                        }
                        return true;
                    }
                }
                return true;
            }
        }

        // Check main dropdown items
        if let Some(top_idx) = self.menu_state.open_top {
            if self.layout.menu_dropdown.contains(mx, my) {
                for &(i, rect) in &self.layout.menu_item_rects {
                    if rect.contains(mx, my) {
                        let entry = self
                            .layout
                            .menus
                            .get(top_idx)
                            .and_then(|t| t.items.get(i))
                            .cloned();
                        match entry {
                            Some(MenuEntry::Action { action, .. }) => {
                                self.menu_state.close();
                                self.run_menu_action(action, true, event_loop);
                            }
                            Some(MenuEntry::Submenu { .. }) => {
                                self.menu_state.selected = Some(i);
                                self.menu_state.open_submenu = Some(i);
                                self.request_redraw();
                            }
                            _ => {}
                        }
                        return true;
                    }
                }
                return true;
            }
        }

        // Clicking top menu bar while open: toggle or switch
        if self.layout.menu_bar.contains(mx, my) {
            for &(idx, rect) in &self.layout.menu_top_rects {
                if rect.contains(mx, my) {
                    if self.menu_state.open_top == Some(idx) {
                        self.menu_state.close();
                    } else {
                        self.menu_state.open_menu(idx, None);
                    }
                    self.request_redraw();
                    return true;
                }
            }
            self.menu_state.close();
            self.request_redraw();
            return true;
        }

        // Clicked outside open menu -> close and consume click
        self.menu_state.close();
        self.request_redraw();
        true
    }

    /// The menu bar while no menu is open: open the clicked menu.
    /// Returns `true` when the click was consumed.
    fn click_menu_bar(&mut self, click: Click) -> bool {
        let Click {
            button,
            x: mx,
            y: my,
            ..
        } = click;
        if !self.layout.menu_bar.contains(mx, my) {
            return false;
        }
        if button == MouseButton::Left {
            for &(idx, rect) in &self.layout.menu_top_rects {
                if rect.contains(mx, my) {
                    self.state.palette.visible = false;
                    self.menu_state.open_menu(idx, None);
                    self.request_redraw();
                    return true;
                }
            }
        }
        true
    }

    /// Command palette: pick an item, or dismiss it.
    /// Returns `true` when the click was consumed.
    fn click_palette(&mut self, click: Click, event_loop: &ActiveEventLoop) -> bool {
        let Click { x: mx, y: my, .. } = click;
        if !self.state.palette.visible {
            return false;
        }
        if !self.layout.palette_box.contains(mx, my) {
            self.state.palette.visible = false;
            self.request_redraw();
            return true;
        }
        for &(idx, rect) in &self.layout.palette_items {
            if rect.contains(mx, my) {
                self.state.palette.selected = idx;
                let req = self.confirm_palette();
                self.handle_ui_request(req, event_loop);
                self.layout.ensure_cursor_visible(&mut self.state);
                self.update_title();
                self.request_redraw();
                return true;
            }
        }
        true
    }

    /// Tab bar: select, close, pin and drag tabs; right-click menu.
    /// Returns `true` when the click was consumed.
    fn click_tab_bar(&mut self, click: Click, event_loop: &ActiveEventLoop) -> bool {
        let Click {
            button,
            x: mx,
            y: my,
            ..
        } = click;
        if !self.layout.tab_bar.contains(mx, my) {
            return false;
        }
        if button == MouseButton::Left && self.layout.new_tab_btn.contains(mx, my) {
            self.state.new_tab();
            self.update_title();
            self.request_redraw();
            return true;
        }
        let on_tabs = self.layout.tabs_view.contains(mx, my);
        for &(idx, tab_r, close_r) in &self.layout.tab_rects {
            if on_tabs && tab_r.contains(mx, my) {
                if button == MouseButton::Right {
                    self.state.palette.visible = false;
                    self.menu_state
                        .open_tab_context(idx, mx as i32, tab_r.bottom(), None);
                } else if button == MouseButton::Middle
                    || (button == MouseButton::Left
                        && close_r.contains(mx, my)
                        && !self.state.documents[idx].pinned)
                {
                    self.state.close_tab(idx);
                    self.check_auto_exit_after_wait(event_loop);
                } else if button == MouseButton::Left {
                    self.state.select_tab(idx);
                    self.drag = DragMode::TabReorder { from_idx: idx };
                }
                self.update_title();
                self.request_redraw();
                return true;
            }
        }
        // Double-click empty tab bar area opens a new tab
        if button == MouseButton::Left {
            let now = Instant::now();
            if now.duration_since(self.last_click_time) < Duration::from_millis(400) {
                self.state.new_tab();
                self.update_title();
            }
            self.last_click_time = now;
            self.request_redraw();
        }
        true
    }

    /// Status bar pills (encoding, line ending, syntax, ...).
    /// Returns `true` when the click was consumed.
    fn click_status_bar(&mut self, click: Click) -> bool {
        let Click {
            button,
            x: mx,
            y: my,
            ..
        } = click;
        if !self.layout.status_bar.contains(mx, my) {
            return false;
        }
        for &(id, rect) in &self.layout.status_pills {
            if rect.contains(mx, my) {
                match id {
                    StatusPillId::Encoding => {
                        if button == MouseButton::Right {
                            self.state.open_palette(PaletteMode::SaveEncoding);
                        } else {
                            self.state.open_palette(PaletteMode::ReopenEncoding);
                        }
                    }
                    StatusPillId::LineEnding => {
                        self.state.open_palette(PaletteMode::LineEnding);
                    }
                    StatusPillId::Syntax => {
                        self.state.open_palette(PaletteMode::Syntax);
                    }
                    StatusPillId::InputMode => {
                        self.state.execute_command(Command::ToggleOverwrite);
                    }
                    StatusPillId::Indent => {
                        let doc = self.state.active_doc_mut();
                        doc.insert_spaces = !doc.insert_spaces;
                        let msg = if doc.insert_spaces {
                            format!("Indent using Spaces ({})", doc.tab_size)
                        } else {
                            format!("Indent using Tabs ({})", doc.tab_size)
                        };
                        self.state.set_status(msg);
                    }
                }
                self.request_redraw();
                return true;
            }
        }
        true
    }

    /// Flip the regex, case or whole-word option and search again.
    fn toggle_find_option(&mut self, id: FindButtonId) {
        let options = &mut self.state.find.options;
        match id {
            FindButtonId::ToggleRegex => options.regex = !options.regex,
            FindButtonId::ToggleCase => options.case_sensitive = !options.case_sensitive,
            FindButtonId::ToggleWholeWord => options.whole_word = !options.whole_word,
            _ => return,
        }
        self.state.find.invalidate();
        self.state.refresh_find_matches();
    }

    /// Find / Replace panel: inputs, option toggles and buttons.
    /// Returns `true` when the click was consumed.
    fn click_find_panel(&mut self, click: Click) -> bool {
        let Click {
            button,
            x: mx,
            y: my,
            ..
        } = click;
        if !(self.state.find.visible && self.layout.find_panel.contains(mx, my)) {
            return false;
        }
        if button != MouseButton::Left {
            return true;
        }
        if self.layout.find_input.contains(mx, my) {
            self.state.find.focus = FindFocus::FindInput;
            self.find_has_focus = true;
            self.request_redraw();
            return true;
        }
        if self.state.find.show_replace && self.layout.replace_input.contains(mx, my) {
            self.state.find.focus = FindFocus::ReplaceInput;
            self.find_has_focus = true;
            self.request_redraw();
            return true;
        }
        for &(id, rect) in &self.layout.find_buttons {
            if rect.contains(mx, my) {
                match id {
                    FindButtonId::ToggleRegex
                    | FindButtonId::ToggleCase
                    | FindButtonId::ToggleWholeWord => self.toggle_find_option(id),
                    FindButtonId::ToggleWrap => {
                        self.state.find.options.wrap_around = !self.state.find.options.wrap_around;
                    }
                    FindButtonId::ToggleInSelection => {
                        self.state.toggle_in_selection();
                    }
                    FindButtonId::TogglePreserveCase => {
                        self.state.find.options.preserve_case =
                            !self.state.find.options.preserve_case;
                    }
                    FindButtonId::FindPrev => {
                        self.state.find_prev();
                        self.layout.ensure_cursor_visible(&mut self.state);
                    }
                    FindButtonId::FindNext => {
                        self.state.find_next();
                        self.layout.ensure_cursor_visible(&mut self.state);
                    }
                    FindButtonId::FindAll => {
                        self.state.find_all_to_cursors();
                        self.layout.ensure_cursor_visible(&mut self.state);
                    }
                    FindButtonId::ReplaceOne => {
                        self.state.replace_one();
                        self.layout.ensure_cursor_visible(&mut self.state);
                    }
                    FindButtonId::ReplaceAll => {
                        self.state.replace_all();
                        self.layout.ensure_cursor_visible(&mut self.state);
                    }
                    FindButtonId::Close => {
                        self.state.find.visible = false;
                        self.find_has_focus = false;
                    }
                }
                self.request_redraw();
                return true;
            }
        }
        true
    }

    /// Vertical scrollbar: jump and start dragging.
    /// Returns `true` when the click was consumed.
    fn click_scrollbar(&mut self, click: Click) -> bool {
        let Click {
            button,
            x: mx,
            y: my,
            ..
        } = click;
        if !(button == MouseButton::Left && self.layout.vscroll_track.contains(mx, my)) {
            return false;
        }
        if self.layout.vscroll_thumb.contains(mx, my) {
            self.drag = DragMode::Scrollbar {
                grab_offset_y: my - self.layout.vscroll_thumb.y as f32,
            };
        } else {
            let ratio = ((my - self.layout.vscroll_track.y as f32)
                / self.layout.vscroll_track.h.max(1) as f32)
                .clamp(0.0, 1.0);
            let max_s = self.layout.max_scroll_y(&self.state);
            self.state.active_doc_mut().scroll_y = ratio * max_s;
            self.drag = DragMode::Scrollbar {
                grab_offset_y: self.layout.vscroll_thumb.h as f32 * 0.5,
            };
        }
        self.request_redraw();
        true
    }

    /// Text area and gutter: place carets, select words/lines, start drags.
    /// Returns `true` when the click was consumed.
    fn click_editor(&mut self, click: Click) -> bool {
        let Click {
            button,
            x: mx,
            y: my,
            mods: KeyMods {
                ctrl, shift, alt, ..
            },
            ..
        } = click;
        if !(self.layout.editor.contains(mx, my) || self.layout.gutter.contains(mx, my)) {
            return false;
        }
        self.find_has_focus = false;

        let (line, col) = self
            .layout
            .pixel_to_line_col(self.state.active_doc(), mx, my);
        let pos = self.state.active_doc().buffer.line_col_to_char(line, col);

        // Column / box selection via Alt+Left-drag or Middle-drag
        if (button == MouseButton::Left && alt) || button == MouseButton::Middle {
            self.state.active_doc_mut().selections = SelectionSet::single(pos);
            self.drag = DragMode::ColumnSelection {
                anchor_line: line,
                anchor_col: col,
            };
            self.request_redraw();
            return true;
        }

        if button != MouseButton::Left {
            return true;
        }

        let now = Instant::now();
        let close_in_time = now.duration_since(self.last_click_time) < Duration::from_millis(400);
        let close_in_space = (mx - self.last_click_pos.0).hypot(my - self.last_click_pos.1) < 6.0;
        if close_in_time && close_in_space {
            self.click_count = (self.click_count % 3) + 1;
        } else {
            self.click_count = 1;
        }
        self.last_click_time = now;
        self.last_click_pos = (mx, my);

        if ctrl {
            self.state
                .active_doc_mut()
                .selections
                .toggle_or_add_caret(pos);
        } else if shift {
            let doc = self.state.active_doc_mut();
            let anchor = doc.selections.primary().anchor;
            doc.selections.set_primary(Selection::range(anchor, pos));
        } else if self.click_count == 2 {
            let doc = self.state.active_doc_mut();
            if let Some((ws, we)) = doc.buffer.word_range_at(pos) {
                doc.selections.set_primary(Selection::range(ws, we));
            }
        } else if self.click_count == 3 {
            let doc = self.state.active_doc_mut();
            let ls = doc.buffer.line_start_char(line);
            let le = doc.buffer.line_end_char_with_eol(line);
            doc.selections.set_primary(Selection::range(ls, le));
        } else {
            self.state.active_doc_mut().selections = SelectionSet::single(pos);
            self.drag = DragMode::TextSelection;
        }
        self.request_redraw();
        true
    }

    fn handle_mouse_move(&mut self, x: f32, y: f32) {
        let before = std::mem::replace(&mut self.mouse_pos, (x, y));

        // Update mouse cursor shape
        if let Some(ref win) = self.window {
            let icon = if self.state.confirm_close.is_some() {
                if self.layout.confirm_buttons.iter().any(|r| r.contains(x, y)) {
                    CursorIcon::Pointer
                } else {
                    CursorIcon::Default
                }
            } else if self.menu_state.has_any_popup() {
                CursorIcon::Default
            } else if self.layout.editor.contains(x, y)
                || (self.state.find.visible
                    && (self.layout.find_input.contains(x, y)
                        || self.layout.replace_input.contains(x, y)))
            {
                CursorIcon::Text
            } else if self.layout.menu_bar.contains(x, y)
                || self.layout.tab_bar.contains(x, y)
                || self.layout.status_bar.contains(x, y)
            {
                CursorIcon::Pointer
            } else {
                CursorIcon::Default
            };
            win.set_cursor(icon);
        }

        if self.state.confirm_close.is_some() {
            self.request_redraw();
            return;
        }

        // The highlighted row follows the mouse, and stays when the mouse is outside the menu
        let row_at = |rects: &[(usize, Rect)]| {
            rects
                .iter()
                .find(|(_, r)| r.contains(x, y))
                .map(|&(i, _)| i)
        };
        if self.menu_state.tab_context.is_some() {
            if let Some(i) = row_at(&self.layout.tab_ctx_item_rects) {
                self.menu_state.selected = Some(i);
            }
            self.request_redraw();
            return;
        }

        // Live hover switching for open menus & cascading submenus
        if self.menu_state.is_open() {
            if self.layout.menu_bar.contains(x, y) {
                for &(idx, rect) in &self.layout.menu_top_rects {
                    if rect.contains(x, y) && self.menu_state.open_top != Some(idx) {
                        self.menu_state.open_menu(idx, None);
                        self.request_redraw();
                        return;
                    }
                }
            }
            // The submenu overlaps the dropdown's edge and is drawn on top
            if self.menu_state.open_submenu.is_some() && self.layout.submenu_dropdown.contains(x, y)
            {
                if let Some(i) = row_at(&self.layout.submenu_item_rects) {
                    self.menu_state.sub_selected = Some(i);
                }
                self.request_redraw();
                return;
            }
            if let Some(top_idx) = self.menu_state.open_top {
                if self.layout.menu_dropdown.contains(x, y) {
                    for &(i, rect) in &self.layout.menu_item_rects {
                        if rect.contains(x, y) {
                            let is_sub = matches!(
                                self.layout.menus.get(top_idx).and_then(|t| t.items.get(i)),
                                Some(MenuEntry::Submenu { .. })
                            );
                            let next_sub = if is_sub { Some(i) } else { None };
                            self.menu_state.selected = Some(i);
                            self.menu_state.sub_selected = None;
                            self.menu_state.open_submenu = next_sub;
                            self.request_redraw();
                            return;
                        }
                    }
                }
            }
            self.request_redraw();
            return;
        }

        match self.drag {
            DragMode::None => {
                // Also when the mouse has just left, to take the highlight away
                let highlights = |(x, y): (f32, f32)| {
                    self.layout.menu_bar.contains(x, y)
                        || self.layout.tab_bar.contains(x, y)
                        || self.layout.status_bar.contains(x, y)
                        || (self.state.find.visible && self.layout.find_panel.contains(x, y))
                        || (self.state.palette.visible && self.layout.palette_box.contains(x, y))
                };
                if highlights(before) || highlights((x, y)) {
                    self.request_redraw();
                }
            }
            DragMode::TextSelection | DragMode::ColumnSelection { .. } => {
                self.extend_dragged_selection();
            }
            DragMode::Scrollbar { grab_offset_y } => {
                let avail =
                    (self.layout.vscroll_track.h - self.layout.vscroll_thumb.h).max(1) as f32;
                let ratio = ((y - grab_offset_y - self.layout.vscroll_track.y as f32) / avail)
                    .clamp(0.0, 1.0);
                let max_s = self.layout.max_scroll_y(&self.state);
                self.state.active_doc_mut().scroll_y = ratio * max_s;
                self.request_redraw();
            }
            DragMode::TabReorder { from_idx } => {
                for &(idx, tab_r, _) in &self.layout.tab_rects {
                    if tab_r.contains(x, y) && idx != from_idx {
                        self.state.move_tab(from_idx, idx);
                        self.drag = DragMode::TabReorder { from_idx: idx };
                        self.request_redraw();
                        break;
                    }
                }
            }
        }
    }

    /// Extend the selection being dragged to the text under the mouse, or to the nearest visible
    /// text when the mouse is outside the editor.
    fn extend_dragged_selection(&mut self) {
        let e = self.layout.editor;
        let (x, y) = (
            self.mouse_pos
                .0
                .clamp(e.x as f32, e.right().max(e.x) as f32),
            self.mouse_pos
                .1
                .clamp(e.y as f32, (e.bottom() - 1).max(e.y) as f32),
        );
        let (line, col) = self.layout.pixel_to_line_col(self.state.active_doc(), x, y);
        let doc = self.state.active_doc_mut();
        match self.drag {
            DragMode::TextSelection => {
                let pos = doc.buffer.line_col_to_char(line, col);
                let anchor = doc.selections.primary().anchor;
                doc.selections.set_primary(Selection::range(anchor, pos));
            }
            DragMode::ColumnSelection {
                anchor_line,
                anchor_col,
            } => {
                doc.selections =
                    SelectionSet::rectangular(&doc.buffer, anchor_line, anchor_col, line, col);
            }
            _ => return,
        }
        self.request_redraw();
    }

    /// While a selection is dragged past an edge of the text, scroll that way, faster the further
    /// out the mouse is. Returns when to call this again, if it is still needed.
    fn scroll_while_dragging(&mut self, now: Instant) -> Option<Instant> {
        const STEP: Duration = Duration::from_millis(30);
        if !matches!(
            self.drag,
            DragMode::TextSelection | DragMode::ColumnSelection { .. }
        ) {
            return None;
        }
        let e = self.layout.editor;
        let outside = |pos: f32, low: i32, high: i32| {
            (pos - high as f32).max(0.0) - (low as f32 - pos).max(0.0)
        };
        let (mx, my) = self.mouse_pos;
        let out_x = outside(mx, e.x, e.right());
        let out_y = outside(my, e.y, e.bottom());
        let max_y = self.layout.max_scroll_y(&self.state);
        let speed = |out: f32, unit: f32| {
            if out == 0.0 {
                0.0
            } else {
                out.signum() * (unit * 0.5 + out.abs() * 0.4).min(unit * 8.0)
            }
        };
        let dy = speed(out_y, self.layout.line_height);
        let mut dx = speed(out_x, self.layout.char_width);
        if dx > 0.0 {
            // No further than the end of the longest line in reach: the one under the mouse
            let row_y = my.clamp(e.y as f32, (e.bottom() - 1).max(e.y) as f32);
            let doc = self.state.active_doc();
            let (line, _) = self.layout.pixel_to_line_col(doc, 0.0, row_y);
            let max_x = self.layout.line_width_px(doc, line) - e.w as f32 * 0.5;
            dx = dx.min((max_x - doc.scroll_x).max(0.0));
        }
        let doc = self.state.active_doc_mut();
        let new_y = (doc.scroll_y + dy).clamp(0.0, max_y);
        let new_x = if doc.word_wrap {
            doc.scroll_x
        } else {
            (doc.scroll_x + dx).max(0.0)
        };
        if (new_x, new_y) == (doc.scroll_x, doc.scroll_y) {
            return None;
        }
        if now.duration_since(self.last_drag_scroll) >= STEP {
            self.last_drag_scroll = now;
            doc.scroll_x = new_x;
            doc.scroll_y = new_y;
            self.extend_dragged_selection();
        }
        Some(self.last_drag_scroll + STEP)
    }

    fn handle_scroll(&mut self, delta: MouseScrollDelta) {
        let (dx, dy) = match delta {
            MouseScrollDelta::LineDelta(lx, ly) => (
                -lx * self.layout.char_width * 4.0,
                -ly * self.layout.line_height * 3.0,
            ),
            MouseScrollDelta::PixelDelta(pos) => (-pos.x as f32, -pos.y as f32),
        };

        // Ctrl+Mouse Wheel zooms font size
        if self.modifiers.control_key() || self.modifiers.super_key() {
            if dy < 0.0 {
                self.state.execute_command(Command::ZoomIn);
            } else if dy > 0.0 {
                self.state.execute_command(Command::ZoomOut);
            }
            self.request_redraw();
            return;
        }

        // Over the tab bar, either direction scrolls the tabs
        if self
            .layout
            .tab_bar
            .contains(self.mouse_pos.0, self.mouse_pos.1)
        {
            if let Some(ref win) = self.window {
                let scale = win.scale_factor() as f32;
                let delta = if dx.abs() > dy.abs() { dx } else { dy };
                layout::scroll_tabs(&mut self.state, self.layout.width, scale, delta);
            }
            self.request_redraw();
            return;
        }

        // Shift+Wheel scrolls horizontally
        let (eff_dx, eff_dy) = if self.modifiers.shift_key() && dx.abs() < 0.01 {
            (dy, 0.0)
        } else {
            (dx, dy)
        };

        let max_y = self.layout.max_scroll_y(&self.state);
        let doc = self.state.active_doc_mut();
        doc.scroll_y = (doc.scroll_y + eff_dy).clamp(0.0, max_y);
        if !doc.word_wrap {
            doc.scroll_x = (doc.scroll_x + eff_dx).max(0.0);
        }
        self.request_redraw();
    }

    fn redraw(&mut self) {
        let (Some(win), Some(surface)) = (self.window.clone(), self.surface.as_mut()) else {
            return;
        };
        let size = win.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        let scale = win.scale_factor() as f32;
        let font_px = self.state.effective_font_size() * scale;
        let char_w = self
            .text_engine
            .measure_mono_cell(&self.state.settings.font_family, font_px);

        // Bring the active tab into view when it changes, but let the wheel scroll it away
        let tab_key = (
            self.state.active_doc().id,
            self.state.active_tab,
            self.state.documents.len(),
            size.width,
        );
        if self.shown_tab != Some(tab_key) {
            self.shown_tab = Some(tab_key);
            layout::scroll_to_active_tab(&mut self.state, size.width as i32, scale);
        }

        self.layout = UiLayout::compute(
            &self.state,
            &self.menu_state,
            size.width as i32,
            size.height as i32,
            scale,
            char_w,
        );
        if self.pending_scroll_to_cursor {
            self.pending_scroll_to_cursor = false;
            self.layout.ensure_cursor_visible(&mut self.state);
            self.layout = UiLayout::compute(
                &self.state,
                &self.menu_state,
                size.width as i32,
                size.height as i32,
                scale,
                char_w,
            );
        }

        let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            return;
        };
        if surface.resize(nw, nh).is_err() {
            return;
        }
        let Ok(mut buffer) = surface.buffer_mut() else {
            return;
        };
        let full = self.frame_dirty.get() || self.base_size != (size.width, size.height);
        if full {
            // Render without carets and keep that, then add the carets on top
            // Commands such as Find All hide the bar, which gives the editor focus again
            let find_focused = self.state.find.visible && self.find_has_focus;
            let mut canvas = Canvas::new(&mut buffer, size.width as usize, size.height as usize);
            renderer::render_frame(
                &mut canvas,
                &mut self.text_engine,
                &mut self.state,
                &self.menu_state,
                &self.layout,
                false,
                find_focused,
                self.mouse_pos,
            );
            self.blink_marks = std::mem::take(&mut canvas.blink_marks);
            self.ime_spot = canvas.ime_spot;
            self.base_frame.clear();
            self.base_frame.extend_from_slice(&buffer);
            self.base_size = (size.width, size.height);
            self.frame_dirty.set(false);
        } else {
            buffer.copy_from_slice(&self.base_frame);
        }
        {
            let mut canvas = Canvas::new(&mut buffer, size.width as usize, size.height as usize);
            if self.caret_visible {
                for &(rect, color) in &self.blink_marks {
                    canvas.fill_rect(rect, color);
                }
            }
            if let (false, Some(spot)) = (self.preedit.is_empty(), self.ime_spot) {
                let t = &self.state.theme;
                draw_preedit(
                    &mut self.text_engine,
                    &mut canvas,
                    spot,
                    &self.preedit,
                    self.preedit_cursor,
                    (t.editor_bg, t.editor_fg, t.caret),
                );
            }
        }
        if self.ime_spot != self.ime_area_sent {
            self.ime_area_sent = self.ime_spot;
            if let Some(r) = self.ime_spot {
                win.set_ime_cursor_area(
                    PhysicalPosition::new(r.x, r.y),
                    PhysicalSize::new(r.w.max(1) as u32, r.h.max(1) as u32),
                );
            }
        }
        // A blink changes only the caret pixels; anything else (expose, resize) repaints all
        let damage: Vec<softbuffer::Rect> = self
            .blink_marks
            .iter()
            .filter_map(|&(r, _)| {
                Some(softbuffer::Rect {
                    x: u32::try_from(r.x).ok()?,
                    y: u32::try_from(r.y).ok()?,
                    width: NonZeroU32::new(u32::try_from(r.w).ok()?)?,
                    height: NonZeroU32::new(u32::try_from(r.h).ok()?)?,
                })
            })
            .collect();
        // Every few blinks present everything anyway, healing any expose that coincided with a
        // blink and was folded into its damage-only present
        let blink_only = !full && std::mem::take(&mut self.blink_redraw);
        if blink_only && !damage.is_empty() && self.damage_presents < 4 {
            self.damage_presents += 1;
            let _ = buffer.present_with_damage(&damage);
        } else {
            self.damage_presents = 0;
            let _ = buffer.present();
        }
    }
}

impl ApplicationHandler<AppEvent> for EditorApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(APP_TITLE)
            .with_window_icon(app_icon())
            .with_inner_size(self.initial_size(event_loop))
            .with_maximized(self.window_state.maximized);
        let attrs = with_app_id(attrs);
        let window = Rc::new(event_loop.create_window(attrs).expect("create window"));
        let context = Context::new(window.clone()).expect("create softbuffer context");
        let surface = Surface::new(&context, window.clone()).expect("create softbuffer surface");

        window.set_ime_allowed(true);
        self.window = Some(window);
        self.surface = Some(surface);
        self.update_title();
        self.request_redraw();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::ConfigChanged => {
                self.state.config_files_changed();
                self.request_redraw();
            }
            AppEvent::Dialog(result) => self.finish_dialog(result, event_loop),
            #[cfg(target_os = "linux")]
            AppEvent::SystemDark(dark) => {
                self.state.set_system_dark(dark);
                self.request_redraw();
            }
            AppEvent::Async(ev) => {
                if self.state.apply_async_event(ev) {
                    self.pending_scroll_to_cursor = true;
                }
                // e.g. a quit that was waiting for a save, or Save As for a closing tab
                if let Some(req) = self.state.take_ui_request() {
                    self.handle_ui_request(req, event_loop);
                }
                self.check_auto_exit_after_wait(event_loop);
                self.update_title();
                self.request_redraw();
            }
            AppEvent::IpcOpen(req, wait_tok) => {
                self.state.apply_ipc_request_with_wait(req, wait_tok);
                self.layout.ensure_cursor_visible(&mut self.state);
                self.update_title();
                if let Some(ref win) = self.window {
                    win.set_minimized(false);
                    win.focus_window();
                    win.request_user_attention(Some(UserAttentionType::Informational));
                }
                self.request_redraw();
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // The theme may have been set to "Auto" since, from a menu or in settings.toml
        self.follow_desktop_theme();
        let now = Instant::now();
        let blink_interval = Duration::from_millis(550);
        let ext_check_interval = Duration::from_secs(2);
        // Blink caret at ~550ms, only while focused so an idle background window stays asleep
        if self.window_focused && now.duration_since(self.last_caret_toggle) >= blink_interval {
            self.caret_visible = !self.caret_visible;
            self.last_caret_toggle = now;
            // Not `request_redraw`: only the caret changed, so the last frame can be reused
            self.blink_redraw = true;
            if let Some(ref win) = self.window {
                win.request_redraw();
            }
        }
        // Back up the session and check for external file modifications every 2 seconds
        if now.duration_since(self.last_ext_check) >= ext_check_interval {
            self.last_ext_check = now;
            let status_before = self.state.status_message.clone();
            self.state.autosave_session();
            self.remember_window_state();
            if self.state.status_message != status_before {
                self.request_redraw();
            }
            if self.state.check_external_modifications() {
                self.update_title();
                self.request_redraw();
            }
        }
        let mut wake = self.last_ext_check + ext_check_interval;
        if self.window_focused {
            wake = wake.min(self.last_caret_toggle + blink_interval);
        }
        if let Some(next) = self.scroll_while_dragging(now) {
            wake = wake.min(next);
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(wake));
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let is_input = match event {
            WindowEvent::CloseRequested
            | WindowEvent::KeyboardInput { .. }
            | WindowEvent::Ime(_)
            | WindowEvent::MouseWheel { .. } => true,
            // A button released over the dialog must still end a drag
            WindowEvent::MouseInput { state, .. } => state == ElementState::Pressed,
            _ => false,
        };
        if self.dialog_open && is_input {
            return;
        }
        match event {
            WindowEvent::CloseRequested => {
                let req = self.state.request_quit();
                self.handle_ui_request(req, event_loop);
                self.request_redraw();
            }
            WindowEvent::ModifiersChanged(mods) => {
                self.modifiers = mods.state();
            }
            WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
            }
            WindowEvent::DroppedFile(path) => {
                self.state.open_file(path);
                self.update_title();
                self.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.handle_mouse_move(position.x as f32, position.y as f32);
            }
            WindowEvent::CursorLeft { .. } if matches!(self.drag, DragMode::None) => {
                self.handle_mouse_move(-1.0, -1.0); // nothing stays highlighted
            }
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Pressed {
                    self.handle_mouse_press(button, event_loop);
                } else {
                    self.drag = DragMode::None;
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.handle_scroll(delta);
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                // Ignore synthetic X11 FocusIn key-down events (e.g. the Enter key still held
                // down in the terminal when our window maps in ~86ms!)
                if !is_synthetic && event.state == ElementState::Pressed {
                    self.handle_key(&event.logical_key, event.text.as_deref(), event_loop);
                }
            }
            WindowEvent::Ime(ime) => self.handle_ime(ime, event_loop),
            WindowEvent::Focused(true) => {
                self.window_focused = true;
                if self.state.check_external_modifications() {
                    self.update_title();
                }
                self.reset_caret_blink();
                self.request_redraw();
            }
            WindowEvent::Focused(false) => {
                // Leave a steady caret rather than freezing it mid-blink
                self.window_focused = false;
                self.caret_visible = true;
                self.request_redraw();
            }
            _ => {}
        }
    }
}

/// The Find option that Alt+letter toggles.
fn find_toggle_for_key(key: &Key) -> Option<FindButtonId> {
    let Key::Character(c) = key else {
        return None;
    };
    match c.to_lowercase().as_str() {
        "r" => Some(FindButtonId::ToggleRegex),
        "c" => Some(FindButtonId::ToggleCase),
        "w" => Some(FindButtonId::ToggleWholeWord),
        _ => None,
    }
}

/// Show the text being composed, underlined, at the input's caret.
fn draw_preedit(
    text_engine: &mut TextEngine,
    canvas: &mut Canvas<'_>,
    spot: Rect,
    text: &str,
    cursor: Option<usize>,
    (bg, fg, line): (Rgba, Rgba, Rgba),
) {
    let font_px = spot.h as f32 * 0.72;
    let cell = (spot.h as f32 * 0.6).max(1.0);
    // Wide (CJK) characters take about two cells
    let cells = |s: &str| -> f32 {
        s.chars()
            .map(|c| if c as u32 >= 0x2E80 { 2.0 } else { 1.0 })
            .sum()
    };
    let w = (cells(text) * cell).ceil() as i32 + 4;
    canvas.fill_rect(Rect::new(spot.x, spot.y, w, spot.h), bg);
    let ty = spot.y + ((spot.h as f32 - font_px * 1.3) / 2.0).round() as i32;
    text_engine.draw_ui_text(canvas, spot.x + 2, ty, text, fg, font_px, false, false);
    canvas.fill_rect(Rect::new(spot.x, spot.bottom() - 2, w, 1), line);
    if let Some(byte) = cursor {
        let before = text.get(..byte).unwrap_or(text);
        let cx = spot.x + 2 + (cells(before) * cell).round() as i32;
        canvas.fill_rect(Rect::new(cx, spot.y + 1, 1, spot.h - 2), line);
    }
}

fn key_to_stroke(key: &Key, ctrl: bool, alt: bool, shift: bool) -> Option<KeyStroke> {
    let k = match key {
        Key::Character(s) => {
            let lower = s.to_ascii_lowercase();
            // Normalize shifted symbol keys for shortcuts like Ctrl++ / Ctrl+=
            match lower.as_str() {
                "+" => "=".to_string(),
                "_" => "-".to_string(),
                other => other.to_string(),
            }
        }
        Key::Named(n) => match n {
            NamedKey::Enter => "enter".into(),
            NamedKey::Escape => "escape".into(),
            NamedKey::Tab => "tab".into(),
            NamedKey::Backspace => "backspace".into(),
            NamedKey::Delete => "delete".into(),
            NamedKey::Insert => "insert".into(),
            NamedKey::ArrowUp => "up".into(),
            NamedKey::ArrowDown => "down".into(),
            NamedKey::ArrowLeft => "left".into(),
            NamedKey::ArrowRight => "right".into(),
            NamedKey::Home => "home".into(),
            NamedKey::End => "end".into(),
            NamedKey::PageUp => "pageup".into(),
            NamedKey::PageDown => "pagedown".into(),
            NamedKey::F1 => "f1".into(),
            NamedKey::F2 => "f2".into(),
            NamedKey::F3 => "f3".into(),
            NamedKey::F4 => "f4".into(),
            NamedKey::F5 => "f5".into(),
            NamedKey::F6 => "f6".into(),
            NamedKey::F7 => "f7".into(),
            NamedKey::F8 => "f8".into(),
            NamedKey::F9 => "f9".into(),
            NamedKey::F10 => "f10".into(),
            NamedKey::F11 => "f11".into(),
            NamedKey::F12 => "f12".into(),
            _ => return None,
        },
        _ => return None,
    };
    Some(KeyStroke {
        ctrl,
        alt,
        shift,
        key: k,
    })
}

fn format_window_title(doc: &Document) -> String {
    let dirty = if doc.is_dirty() { "● " } else { "" };
    if let Some(ref p) = doc.file_path {
        format!("{dirty}{} — {APP_TITLE}", p.display())
    } else {
        format!("{dirty}{} — {APP_TITLE}", doc.display_title())
    }
}

/// Call `on_change` whenever one of `files`, which are in `dir`, is written, replaced or removed.
fn watch_config_files(
    dir: &Path,
    files: [PathBuf; 2],
    mut on_change: impl FnMut() + Send + 'static,
) -> Option<RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |res: Result<Event, _>| {
        // Opening and reading are reported too. Reloading reads the files, so reacting to that
        // would reload forever.
        if res.is_ok_and(|ev| !ev.kind.is_access() && ev.paths.iter().any(|p| files.contains(p))) {
            on_change();
        }
    })
    .ok()?;
    let _ = watcher.watch(dir, RecursiveMode::NonRecursive);
    Some(watcher)
}

fn main() {
    let args = CliArgs::parse();

    let mut parsed_files = Vec::new();
    let mut stdin_bytes = None;
    for arg in &args.files {
        let piped = if arg.as_bytes() == b"-" {
            let mut buf = Vec::new();
            Some(std::io::stdin().read_to_end(&mut buf).map(|_| buf))
        } else {
            read_process_substitution(Path::new(arg))
        };
        match piped {
            None => parsed_files.push(parse_file_arg(arg)),
            Some(Err(e)) => eprintln!("subnotepad: could not read {}: {e}", arg.display()),
            Some(Ok(_)) if stdin_bytes.is_some() => {
                eprintln!("subnotepad: only one piped input can be opened at a time");
            }
            Some(Ok(bytes)) => stdin_bytes = Some(bytes),
        }
    }

    let ipc_req = IpcOpenRequest {
        files: parsed_files,
        stdin_bytes,
        wait: args.wait,
    };

    // By default, forward files / stdin pipe to an already-running subnotepad window
    let primary_lock = if args.new_window {
        None
    } else {
        match ipc::forward_or_become_primary(&ipc_req) {
            Startup::Forwarded => return,
            Startup::Primary(lock) => Some(lock),
            Startup::Standalone(reason) => {
                eprintln!("subnotepad: opening a separate window: {reason}");
                None
            }
        }
    };

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("create event loop");
    let proxy = event_loop.create_proxy();

    let mut app = EditorApp::new(ipc_req, primary_lock, proxy);
    let run = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        event_loop.run_app(&mut app)
    }));
    match run {
        Ok(result) => result.expect("run app"),
        Err(panic) => {
            // Save what we can before going down; the panic message is already on stderr
            match app.state.emergency_backup() {
                Ok(files) if files.is_empty() => {
                    eprintln!("subnotepad crashed; open tabs and unsaved text were backed up and will be restored on the next start");
                }
                Ok(files) => {
                    eprintln!("subnotepad crashed; unsaved text was written to:");
                    for f in files {
                        eprintln!("  {}", f.display());
                    }
                }
                Err(e) => eprintln!("subnotepad crashed and could not back up unsaved text: {e}"),
            }
            std::panic::resume_unwind(panic);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use editor_core::Settings;

    #[test]
    fn file_arguments_may_name_a_line_and_column() {
        let parse = |raw: &[u8]| parse_file_arg(OsStr::from_bytes(raw));
        let path = |raw: &[u8]| PathBuf::from(OsStr::from_bytes(raw));
        assert_eq!(parse(b"/no/a.txt"), (path(b"/no/a.txt"), None, None));
        assert_eq!(parse(b"/no/a.txt:7"), (path(b"/no/a.txt"), Some(7), None));
        assert_eq!(
            parse(b"/no/a.txt:7:3"),
            (path(b"/no/a.txt"), Some(7), Some(3))
        );
        assert_eq!(parse(b"/no/a:b"), (path(b"/no/a:b"), None, None));
        assert_eq!(parse(b"/no/a:b:7"), (path(b"/no/a:b"), Some(7), None));
        // Not valid UTF-8
        assert_eq!(
            parse(b"/no/za\xbf.txt:7"),
            (path(b"/no/za\xbf.txt"), Some(7), None)
        );
        let args = CliArgs::try_parse_from([OsStr::new("x"), OsStr::from_bytes(b"za\xbf.txt")]);
        assert_eq!(args.unwrap().files, [OsStr::from_bytes(b"za\xbf.txt")]);
    }

    #[test]
    fn find_option_letters_match_either_case() {
        let toggle = |c: &str| find_toggle_for_key(&Key::Character(c.into()));
        assert!(matches!(toggle("r"), Some(FindButtonId::ToggleRegex)));
        assert!(matches!(toggle("C"), Some(FindButtonId::ToggleCase)));
        assert!(matches!(toggle("w"), Some(FindButtonId::ToggleWholeWord)));
        assert!(toggle("x").is_none());
        assert!(find_toggle_for_key(&Key::Named(NamedKey::Enter)).is_none());
    }

    #[test]
    fn test_window_title_includes_lowercase_name_and_version() {
        assert_eq!(
            APP_TITLE,
            format!("subnotepad {}", env!("CARGO_PKG_VERSION"))
        );
        let settings = Settings::default();
        let mut doc = Document::new_untitled(1, &settings, "base16-ocean.dark");
        assert_eq!(format_window_title(&doc), format!("Untitled — {APP_TITLE}"));

        doc.insert_text("x", None);
        assert_eq!(
            format_window_title(&doc),
            format!("● Untitled — {APP_TITLE}")
        );

        doc.file_path = Some(PathBuf::from("/tmp/notes.txt"));
        assert_eq!(
            format_window_title(&doc),
            format!("● /tmp/notes.txt — {APP_TITLE}")
        );
    }

    #[test]
    fn reading_a_config_file_does_not_count_as_a_change() {
        // Not the shared test config directory: other tests write there
        let dir = std::env::temp_dir().join(format!("subnotepad_watch_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let files = [dir.join("settings.toml"), dir.join("keymap.toml")];
        for f in &files {
            std::fs::write(f, "").unwrap();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let watcher = watch_config_files(&dir, files.clone(), move || {
            let _ = tx.send(());
        });
        assert!(watcher.is_some());

        for f in &files {
            std::fs::read(f).unwrap();
        }
        assert!(rx.recv_timeout(Duration::from_millis(500)).is_err());

        let changed = || {
            let seen = rx.recv_timeout(Duration::from_secs(10)).is_ok();
            while rx.recv_timeout(Duration::from_millis(200)).is_ok() {}
            seen
        };
        for f in &files {
            std::fs::write(f, "# edited").unwrap();
            assert!(changed(), "{} was written", f.display());
            // Many editors save by replacing the file
            let tmp = dir.join("new.tmp");
            std::fs::write(&tmp, "# replaced").unwrap();
            std::fs::rename(&tmp, f).unwrap();
            assert!(changed(), "{} was replaced", f.display());
        }

        drop(watcher);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_insert_key_maps_to_toggle_overwrite_command() {
        editor_core::test_support::isolate_config_dir();
        let state = EditorState::new_with_options(&[], false);
        let ks = key_to_stroke(&Key::Named(NamedKey::Insert), false, false, false).unwrap();
        assert_eq!(ks.key, "insert");
        assert_eq!(
            state.keymap.lookup_single(&ks),
            Some(Command::ToggleOverwrite)
        );

        // Shift+Insert should not match bare Ins toggle
        let shift_ins = key_to_stroke(&Key::Named(NamedKey::Insert), false, false, true).unwrap();
        assert_eq!(state.keymap.lookup_single(&shift_ins), None);
    }
}
