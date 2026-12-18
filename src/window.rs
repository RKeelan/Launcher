//! The launcher's window: a borderless pop-up centred on the monitor holding
//! the mouse cursor, which closes on Escape, Enter or losing activation.

use std::cell::RefCell;
use std::time::Instant;

use windows::Win32::Foundation::{HGLOBAL, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND,
    DWMWINDOWATTRIBUTE, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
    UpdateWindow,
};
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_RETURN, VK_RIGHT,
    VK_SHIFT, VK_TAB, VK_UP, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, IDC_ARROW,
    LoadCursorW, MB_ICONERROR, MB_OK, MSG, MessageBoxW, PostMessageW, PostQuitMessage,
    RegisterClassExW, SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowPos, ShowWindow, TranslateMessage, WA_INACTIVE, WM_ACTIVATE, WM_APP, WM_CHAR,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_KEYDOWN, WM_PAINT, WM_SETTINGCHANGE,
    WM_SIZE, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{BOOL, HSTRING, PCWSTR, w};

use crate::editor::Editor;
use crate::files::Files;
use crate::history::{self, History};
use crate::launch;
use crate::listing::Lister;
use crate::render::{Active, Renderer};
use crate::settings::{Program, Settings};
use crate::timing::Timing;
use crate::ui::{self, HEIGHT, Theme, WIDTH};

const CLASS: PCWSTR = w!("Launcher");

/// Where Windows keeps the light or dark setting for apps, under
/// `HKEY_CURRENT_USER`.
const PERSONALIZE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");

/// The message the lister's worker posts when a directory listing is ready.
const LISTED: u32 = WM_APP;

/// The clipboard format of UTF-16 text.
const CF_UNICODETEXT: u32 = 13;

/// The window's state, reached from the window procedure. One window per
/// thread.
struct App {
    programs: &'static [Program],
    editor: Editor<'static>,
    /// Lists directories for completing path arguments.
    lister: Lister,
    /// The program started, by index, and the values of its arguments, to
    /// be recorded in the history once the window has closed.
    started: Option<(usize, Vec<String>)>,
    theme: Theme,
    dpi: u32,
    renderer: Active,
    timing: Option<Timing>,
    painted: bool,
    /// When the last unhandled key went down; the character it produces
    /// arrives as `WM_CHAR` after it.
    key_down: Option<Instant>,
    /// The first half of a character outside the Basic Multilingual Plane.
    high_surrogate: Option<u16>,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Reads the settings and history, opens the window and runs it until it
/// closes, then records any program started in the history and writes the
/// timing log if timing is on.
pub fn run(mut timing: Option<Timing>) {
    if let Some(t) = &mut timing {
        t.mark("main");
    }
    let files = Files::from_env();
    let settings = match Settings::load(&files.settings) {
        Ok(settings) => settings,
        Err(error) => {
            let path = files.settings.display();
            show_error(&format!("Could not read {path}.\n\n{error}"));
            return;
        }
    };
    // A history that can't be read leaves the suggestions empty, and isn't
    // overwritten.
    let history = History::load(&files.history).unwrap_or_default();
    if let Some(t) = &mut timing {
        t.mark("files");
    }
    // Both live until the process exits.
    let settings: &'static Settings = Box::leak(Box::new(settings));
    let history: &'static History = Box::leak(Box::new(history));
    let Ok(hwnd) = open(timing, &settings.programs, history) else {
        return;
    };
    // SAFETY: the window is live; failures leave it hidden or in the
    // background, which the user can see.
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
    }
    APP.with(|cell| {
        if let Some(timing) = cell
            .borrow_mut()
            .as_mut()
            .and_then(|app| app.timing.as_mut())
        {
            timing.mark("shown");
        }
    });
    // SAFETY: the window is live.
    let _ = unsafe { UpdateWindow(hwnd) };
    let mut message = MSG::default();
    // SAFETY: the pointer is to a live local. GetMessageW returns 0 for
    // WM_QUIT and -1 on error; both end the loop.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // SAFETY: the message came from GetMessageW.
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    let Some(app) = APP.with(|cell| cell.borrow_mut().take()) else {
        return;
    };
    if let Some((index, values)) = app.started {
        // Read again, so a launcher closed meanwhile keeps its entry.
        if let Ok(mut history) = History::load(&files.history) {
            history.record(&settings.programs[index], &values, history::now());
            let _ = history.save(&files.history);
        }
    }
    if let Some(timing) = app.timing {
        Timing::write(&timing.key_lines());
    }
}

/// Shows an error in a message box.
pub(crate) fn show_error(text: &str) {
    let text = HSTRING::from(text);
    // SAFETY: the strings are live and null-terminated.
    unsafe { MessageBoxW(None, &text, w!("Launcher"), MB_OK | MB_ICONERROR) };
}

/// Creates the window, hidden, and its state.
fn open(
    mut timing: Option<Timing>,
    programs: &'static [Program],
    history: &'static History,
) -> windows::core::Result<HWND> {
    // SAFETY: a null module name means this executable.
    let instance = unsafe { GetModuleHandleW(None) }?;
    let class = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(procedure),
        hInstance: instance.into(),
        // SAFETY: a system cursor; failure gives no cursor.
        hCursor: unsafe { LoadCursorW(None, IDC_ARROW) }.unwrap_or_default(),
        lpszClassName: CLASS,
        ..Default::default()
    };
    // SAFETY: the class structure is live. Registering a second time fails
    // harmlessly, leaving the first registration.
    unsafe { RegisterClassExW(&class) };

    let work = work_area();
    let (x, y) = ((work.left + work.right) / 2, (work.top + work.bottom) / 2);
    // Made one pixel square at the work area's centre, so it has that
    // monitor's DPI, then sized for it.
    // SAFETY: the class is registered and the strings are static.
    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            CLASS,
            w!("Launcher"),
            WS_POPUP,
            x,
            y,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
    }?;
    // SAFETY: the window is live.
    let dpi = unsafe { GetDpiForWindow(hwnd) }.max(96);
    let placed = place(work, dpi);
    // SAFETY: the window is live.
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            placed.left,
            placed.top,
            placed.right - placed.left,
            placed.bottom - placed.top,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )
    }?;
    let dark = apps_dark();
    set_attribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND);
    set_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, BOOL::from(dark));
    if let Some(t) = &mut timing {
        t.mark("window");
    }
    let renderer = Active::create(hwnd, &mut |name| {
        if let Some(t) = &mut timing {
            t.mark(name);
        }
    })?;
    if let Some(t) = &mut timing {
        t.mark("renderer");
    }
    // The worker thread can't hold the handle itself, so it gets its value.
    let raw = hwnd.0 as usize;
    let lister = Lister::new(std::env::var("USERPROFILE").ok(), move || {
        // SAFETY: PostMessageW checks the handle, and fails harmlessly once
        // the window is gone.
        let _ = unsafe { PostMessageW(Some(HWND(raw as _)), LISTED, WPARAM(0), LPARAM(0)) };
    });
    let app = App {
        programs,
        editor: Editor::new(programs, history),
        lister,
        started: None,
        theme: Theme::new(dark),
        dpi,
        renderer,
        timing,
        painted: false,
        key_down: None,
        high_surrogate: None,
    };
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    Ok(hwnd)
}

/// The work area of the monitor holding the mouse cursor.
fn work_area() -> RECT {
    let mut cursor = POINT::default();
    // SAFETY: the pointer is to a live local. On failure the point stays at
    // the origin, on the primary monitor.
    let _ = unsafe { GetCursorPos(&mut cursor) };
    // SAFETY: plain values.
    let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST) };
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: the monitor came from MonitorFromPoint and the structure is a
    // live local with its size set.
    if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        info.rcWork
    } else {
        RECT {
            left: 0,
            top: 0,
            right: 1280,
            bottom: 720,
        }
    }
}

/// The window's rectangle, centred in `work`, at `dpi`.
fn place(work: RECT, dpi: u32) -> RECT {
    let scale = dpi as f32 / 96.0;
    let width = (WIDTH * scale).round() as i32;
    let height = (HEIGHT * scale).round() as i32;
    let left = work.left + (work.right - work.left - width) / 2;
    let top = work.top + (work.bottom - work.top - height) / 2;
    RECT {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

/// Whether apps should be dark, per the user's setting. Windows treats a
/// missing setting as light.
fn apps_dark() -> bool {
    let mut light = 1u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the value and size are live locals of the size given.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            PERSONALIZE,
            w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut light).cast()),
            Some(&mut size),
        )
    };
    result.is_ok() && light == 0
}

/// Sets one of the window's DWM attributes. Failure, as on Windows versions
/// without the attribute, leaves the default.
fn set_attribute<T: Copy>(hwnd: HWND, attribute: DWMWINDOWATTRIBUTE, value: T) {
    // SAFETY: the value is a live local of the size given, and each caller
    // passes the type the attribute takes.
    let _ = unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute,
            (&raw const value).cast(),
            size_of::<T>() as u32,
        )
    };
}

fn key_pressed(key: VIRTUAL_KEY) -> bool {
    // SAFETY: a plain value.
    unsafe { GetKeyState(i32::from(key.0)) < 0 }
}

/// The text on the clipboard, if it holds any.
fn clipboard_text(hwnd: HWND) -> Option<String> {
    // SAFETY: the window is live. Another program holding the clipboard
    // open makes this fail, which pastes nothing.
    unsafe { OpenClipboard(Some(hwnd)) }.ok()?;
    let text = locked_text();
    // SAFETY: the clipboard was opened above.
    let _ = unsafe { CloseClipboard() };
    text
}

/// The clipboard's Unicode text, read while the clipboard is open.
fn locked_text() -> Option<String> {
    // SAFETY: the caller has opened the clipboard.
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) }.ok()?;
    // The clipboard's text is a global memory object.
    let global = HGLOBAL(handle.0);
    // SAFETY: the handle came from the clipboard, which owns it while it is
    // open.
    let pointer = unsafe { GlobalLock(global) }.cast::<u16>();
    if pointer.is_null() {
        return None;
    }
    // SAFETY: as above.
    let units = unsafe { GlobalSize(global) } / size_of::<u16>();
    // SAFETY: the object is locked, and GlobalSize gives its size, so the
    // slice is within it.
    let slice = unsafe { std::slice::from_raw_parts(pointer, units) };
    let length = slice.iter().position(|&u| u == 0).unwrap_or(units);
    let text = String::from_utf16_lossy(&slice[..length]);
    // SAFETY: the object was locked above. GlobalUnlock reports an error
    // when the lock count reaches zero, which is expected.
    let _ = unsafe { GlobalUnlock(global) };
    Some(text)
}

/// Asks the window to close once the current message is handled.
fn close(hwnd: HWND) {
    // SAFETY: PostMessageW checks the handle.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
}

impl App {
    /// Handles a message, or returns `None` for the default handling.
    fn handle(
        &mut self,
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        at: Instant,
    ) -> Option<LRESULT> {
        let changed = match message {
            WM_PAINT => {
                self.paint(hwnd);
                return Some(LRESULT(0));
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_KEYDOWN => {
                let ctrl = key_pressed(VK_CONTROL);
                match VIRTUAL_KEY(wparam.0 as u16) {
                    VK_ESCAPE => {
                        close(hwnd);
                        false
                    }
                    VK_RETURN => {
                        self.start(hwnd);
                        false
                    }
                    VK_TAB if key_pressed(VK_SHIFT) => self.editor.back(),
                    VK_TAB => self.editor.tab(),
                    VK_UP => self.editor.select(-1),
                    VK_DOWN => self.editor.select(1),
                    VK_RIGHT => self.editor.complete(),
                    VK_BACK if ctrl => self.editor.delete_word(),
                    VK_BACK => self.editor.backspace(),
                    VK_V if ctrl => clipboard_text(hwnd).is_some_and(|t| self.editor.paste(&t)),
                    _ => {
                        self.key_down = Some(at);
                        return None;
                    }
                }
            }
            WM_CHAR => {
                let unit = wparam.0 as u16;
                let c = if (0xD800..0xDC00).contains(&unit) {
                    self.high_surrogate = Some(unit);
                    return Some(LRESULT(0));
                } else if let Some(high) = self.high_surrogate.take() {
                    char::decode_utf16([high, unit]).next().and_then(Result::ok)
                } else {
                    char::from_u32(u32::from(unit))
                };
                c.is_some_and(|c| self.editor.type_char(c))
            }
            LISTED => {
                let mut changed = false;
                for listing in self.lister.take() {
                    changed |= self.editor.set_listing(listing);
                }
                changed
            }
            WM_ACTIVATE => {
                if u32::from(wparam.0 as u16) == WA_INACTIVE {
                    close(hwnd);
                }
                return None;
            }
            WM_DPICHANGED => {
                self.dpi = u32::from((wparam.0 >> 16) as u16);
                // SAFETY: WM_DPICHANGED's lParam points to the suggested
                // window rectangle, valid for the message.
                let r = unsafe { *(lparam.0 as *const RECT) };
                // SAFETY: the window is live.
                let _ = unsafe {
                    SetWindowPos(
                        hwnd,
                        None,
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    )
                };
                true
            }
            WM_SIZE => {
                let (width, height) = (lparam.0 as u32 & 0xffff, (lparam.0 as u32 >> 16) & 0xffff);
                self.renderer.resized(width, height);
                true
            }
            WM_SETTINGCHANGE => {
                let dark = apps_dark();
                set_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, BOOL::from(dark));
                self.theme = Theme::new(dark);
                true
            }
            _ => return None,
        };
        if changed {
            if let Some(directory) = self.editor.unlisted() {
                self.lister.request(directory);
            }
            // SAFETY: the window is live.
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
            if matches!(message, WM_KEYDOWN | WM_CHAR)
                && let Some(timing) = &mut self.timing
            {
                timing.key(self.key_down.take().unwrap_or(at));
            }
        }
        Some(LRESULT(0))
    }

    /// Starts the program on the input line, if one matches, and closes the
    /// window. The program is started while the launcher still has the
    /// foreground, so it can take it.
    fn start(&mut self, hwnd: HWND) {
        let Some((index, values)) = self.editor.enter() else {
            return;
        };
        let program = &self.programs[index];
        let home = std::env::var("USERPROFILE").ok();
        let values = launch::resolve(program, &values, home.as_deref());
        let result = launch::start(program, &values);
        // SAFETY: the window is live.
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        match result {
            Ok(()) => self.started = Some((index, values)),
            Err(error) => show_error(&format!(
                "Could not start {}.\n\n{}",
                program.name,
                error.message()
            )),
        }
        close(hwnd);
    }

    fn paint(&mut self, hwnd: HWND) {
        let App {
            editor,
            theme,
            dpi,
            renderer,
            ..
        } = self;
        let scale = *dpi as f32 / 96.0;
        renderer.paint(hwnd, &mut |canvas, width| {
            ui::paint(editor, theme, scale, width, canvas)
        });
        let Some(timing) = &mut self.timing else {
            return;
        };
        timing.painted();
        if !self.painted {
            self.painted = true;
            timing.mark("paint");
            // Waiting for the next composition approximates the moment the
            // frame reaches the screen.
            // SAFETY: DwmFlush has no arguments.
            let _ = unsafe { DwmFlush() };
            timing.mark("composed");
            Timing::write(&[timing.startup_line()]);
        }
    }
}

extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let at = Instant::now();
    if message == WM_DESTROY {
        // SAFETY: PostQuitMessage takes a plain value.
        unsafe { PostQuitMessage(0) };
    }
    // A message sent while another is being handled, as SetWindowPos sends
    // WM_SIZE, finds the state borrowed and gets the default handling.
    let handled = APP.with(|cell| {
        let mut slot = cell.try_borrow_mut().ok()?;
        slot.as_mut()?.handle(hwnd, message, wparam, lparam, at)
    });
    // SAFETY: the arguments are the ones Windows passed.
    handled.unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, message, wparam, lparam) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::{DestroyWindow, SendMessageW};

    fn send(hwnd: HWND, message: u32, wparam: usize) {
        // SAFETY: the window is live and the message takes plain values.
        unsafe { SendMessageW(hwnd, message, Some(WPARAM(wparam)), Some(LPARAM(0))) };
    }

    fn segments() -> Vec<String> {
        APP.with(|cell| cell.borrow().as_ref().unwrap().editor.segments().to_vec())
    }

    #[test]
    fn the_window_is_placed_in_the_centre_of_the_work_area() {
        let work = RECT {
            left: 100,
            top: 0,
            right: 2020,
            bottom: 1040,
        };
        let placed = place(work, 144);
        assert_eq!(placed.right - placed.left, 960);
        assert_eq!(placed.left - work.left, work.right - placed.right);
        assert_eq!(placed.bottom - placed.top, (HEIGHT * 1.5).round() as i32);
        let _ = apps_dark();
    }

    #[test]
    fn keystrokes_edit_the_line() {
        let (settings, history) = crate::samples::load();
        let hwnd = open(Some(Timing::start()), &settings.programs, history).unwrap();
        for c in "rob".encode_utf16() {
            send(hwnd, WM_CHAR, c as usize);
        }
        assert_eq!(segments(), ["rob"]);
        send(hwnd, WM_KEYDOWN, VK_TAB.0 as usize);
        assert_eq!(segments(), ["Robocopy", "", "", ""]);
        send(hwnd, WM_KEYDOWN, VK_DOWN.0 as usize);
        send(hwnd, WM_KEYDOWN, VK_UP.0 as usize);
        send(hwnd, WM_KEYDOWN, VK_RIGHT.0 as usize);
        assert_eq!(segments()[1], r"C:\Src\website");
        send(hwnd, WM_KEYDOWN, VK_BACK.0 as usize);
        assert_eq!(segments()[1], r"C:\Src\websit");
        // A character outside the Basic Multilingual Plane comes in halves.
        for unit in "𝄞".encode_utf16() {
            send(hwnd, WM_CHAR, unit as usize);
        }
        assert_eq!(segments()[1], r"C:\Src\websit𝄞");
        send(hwnd, WM_KEYDOWN, 'A' as usize);
        // Marking the window as painted keeps the test from writing a
        // start-up line to the timing log.
        APP.with(|cell| cell.borrow_mut().as_mut().unwrap().painted = true);
        send(hwnd, WM_PAINT, 0);
        send(hwnd, WM_SIZE, 0);
        send(hwnd, WM_SETTINGCHANGE, 0);
        send(hwnd, WM_ERASEBKGND, 0);
        send(hwnd, WM_KEYDOWN, VK_ESCAPE.0 as usize);
        let keys = APP.with(|cell| {
            let app = cell.borrow();
            let app = app.as_ref().unwrap();
            assert!(app.painted);
            app.timing.as_ref().unwrap().key_lines().len()
        });
        assert_eq!(keys, 1, "keystrokes since the last paint count as one");
        // SAFETY: the window is live.
        unsafe { DestroyWindow(hwnd) }.unwrap();
        APP.with(|cell| cell.borrow_mut().take());
    }

    #[test]
    fn a_path_is_completed_from_its_folder() {
        let folder = std::env::temp_dir().join(format!("launcher-window-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("Projects")).unwrap();
        let settings = Settings::parse(
            r#"{"programs": [{"name": "Explorer", "path": "explorer.exe",
                "arguments": [{"name": "Folder", "kind": "path"}]}]}"#,
        )
        .unwrap();
        let settings: &'static Settings = Box::leak(Box::new(settings));
        let history: &'static History = Box::leak(Box::default());
        let hwnd = open(None, &settings.programs, history).unwrap();
        send(hwnd, WM_KEYDOWN, VK_TAB.0 as usize);
        let typed = format!(r"{}\Pro", folder.display());
        for c in typed.encode_utf16() {
            send(hwnd, WM_CHAR, c as usize);
        }
        let ghost = || APP.with(|cell| cell.borrow().as_ref().unwrap().editor.ghost());
        // The worker posts its listing to this thread's queue, which the
        // test doesn't pump, so the message is sent here until the listing
        // has arrived.
        for _ in 0..500 {
            send(hwnd, LISTED, 0);
            if !ghost().is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(ghost(), "jects");
        // SAFETY: the window is live.
        unsafe { DestroyWindow(hwnd) }.unwrap();
        APP.with(|cell| cell.borrow_mut().take());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn enter_starts_the_program() {
        let settings = Settings::parse(
            r#"{"programs": [{"name": "Command Prompt", "path": "%SystemRoot%\\System32\\cmd.exe",
                "arguments": [{"name": "Command", "kind": "text"}],
                "commandLine": "/c {Command}"}]}"#,
        )
        .unwrap();
        let settings: &'static Settings = Box::leak(Box::new(settings));
        let history: &'static History = Box::leak(Box::default());
        let hwnd = open(None, &settings.programs, history).unwrap();
        send(hwnd, WM_KEYDOWN, VK_TAB.0 as usize);
        for c in "rem".encode_utf16() {
            send(hwnd, WM_CHAR, c as usize);
        }
        send(hwnd, WM_KEYDOWN, VK_RETURN.0 as usize);
        let started = APP.with(|cell| cell.borrow_mut().as_mut().unwrap().started.take());
        assert_eq!(started, Some((0, vec!["rem".to_owned()])));
        // SAFETY: the window is live.
        unsafe { DestroyWindow(hwnd) }.unwrap();
        APP.with(|cell| cell.borrow_mut().take());
    }
}
