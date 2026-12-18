//! `launcher listen`: a resident process that registers Ctrl+Alt+L with
//! `RegisterHotKey` and starts a new launcher each time it is pressed.
//! `launcher install` starts it, and adds it to the programs Windows starts
//! at sign-in.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::process::Command;

use windows::Win32::Foundation::{
    CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::Security::{TOKEN_DUPLICATE, TOKEN_IMPERSONATE, TOKEN_QUERY};
use windows::Win32::System::Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_SYNCHRONIZE, WaitForSingleObject,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DispatchMessageW,
    FindWindowExW, GetMessageW, GetWindowThreadProcessId, HWND_MESSAGE, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_DESTROY,
    WM_HOTKEY, WNDCLASSEXW,
};
use windows::core::{PCWSTR, w};

use crate::window::show_error;

/// The class of the listener's message-only window, by which `launcher
/// install` and `launcher uninstall` find a running listener to stop it.
pub const CLASS: PCWSTR = w!("Launcher listener");

/// How long stopping a listener waits for its process to exit, in
/// milliseconds.
const STOP_TIMEOUT: u32 = 5000;

/// Runs the listener until its window is closed. If one is already running,
/// returns at once.
pub fn run() {
    if find(CLASS).is_some() {
        return;
    }
    let hwnd = match create(CLASS) {
        Ok(hwnd) => hwnd,
        Err(e) => {
            show_error(&format!("Could not start the listener: {}", e.message()));
            return;
        }
    };
    // SAFETY: the window is live and belongs to this thread.
    let registered = unsafe {
        RegisterHotKey(
            Some(hwnd),
            1,
            MOD_CONTROL | MOD_ALT | MOD_NOREPEAT,
            u32::from(b'L'),
        )
    };
    if let Err(e) = registered {
        show_error(&format!(
            "Could not register Ctrl+Alt+L, which another program may be using: {}",
            e.message()
        ));
        return;
    }
    pump();
}

/// Creates the listener's message-only window, with a class of its own.
fn create(class: PCWSTR) -> windows::core::Result<HWND> {
    // SAFETY: a null module name means this executable.
    let instance = unsafe { GetModuleHandleW(None) }?;
    let class_info = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(procedure),
        hInstance: instance.into(),
        lpszClassName: class,
        ..Default::default()
    };
    // SAFETY: the class structure is live. Registering a second time fails
    // harmlessly, leaving the first registration.
    unsafe { RegisterClassExW(&class_info) };
    // SAFETY: the class is registered and its name is static.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            class,
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(instance.into()),
            None,
        )
    }
}

/// Runs this thread's message loop until `WM_QUIT`.
fn pump() {
    let mut message = MSG::default();
    // SAFETY: the pointer is to a live local. GetMessageW returns 0 for
    // WM_QUIT and -1 on error; both end the loop.
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        // SAFETY: the message came from GetMessageW.
        unsafe { DispatchMessageW(&message) };
    }
}

extern "system" fn procedure(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_HOTKEY => {
            start_launcher();
            LRESULT(0)
        }
        WM_DESTROY => {
            // SAFETY: no pointers.
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        // SAFETY: the arguments are the ones the window procedure was given.
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Starts this executable as the launcher, with the user's current
/// environment rather than the one the listener started with.
fn start_launcher() {
    let executable = match std::env::current_exe() {
        Ok(executable) => executable,
        Err(e) => {
            show_error(&format!("Could not find the running executable: {e}"));
            return;
        }
    };
    // Receiving the hotkey lets the listener take the foreground. This passes
    // that on, so the launcher's window can take it. Failure leaves the
    // window in the background, which the user can see.
    // SAFETY: no pointers.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    let mut command = Command::new(&executable);
    if let Some(variables) = environment() {
        command.env_clear().envs(variables);
    }
    if let Err(e) = command.spawn() {
        show_error(&format!("Could not start {}: {e}", executable.display()));
    }
}

/// The user's environment as Windows would give it to a newly started
/// program, so that variables changed since the listener started, such as
/// `PATH` after installing a program, reach the programs the launcher starts.
fn environment() -> Option<Vec<(OsString, OsString)>> {
    let mut token = HANDLE::default();
    // SAFETY: the pseudo-handle for this process needs no closing, and the
    // token pointer is to a live local.
    unsafe {
        OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_IMPERSONATE,
            &mut token,
        )
    }
    .ok()?;
    let mut block = std::ptr::null_mut();
    // SAFETY: the token is live, and the block pointer is to a live local.
    let created = unsafe { CreateEnvironmentBlock(&mut block, Some(token), false) };
    // SAFETY: the token was opened above and is not used again.
    let _ = unsafe { CloseHandle(token) };
    created.ok()?;
    // SAFETY: CreateEnvironmentBlock succeeded, so the block holds
    // null-terminated strings ending with an empty one.
    let units = unsafe { block_units(block.cast()) };
    let variables = parse_environment(units);
    // SAFETY: the block came from CreateEnvironmentBlock, and `units`, which
    // borrows it, is not used again.
    let _ = unsafe { DestroyEnvironmentBlock(block) };
    Some(variables)
}

/// The UTF-16 units of an environment block, up to its final null.
///
/// # Safety
///
/// `block` must point to null-terminated strings ending with an empty one,
/// which outlive the returned slice.
unsafe fn block_units<'a>(block: *const u16) -> &'a [u16] {
    let mut length = 0;
    // SAFETY: the caller guarantees the block ends with two nulls, so each
    // unit read is inside it.
    while unsafe { *block.add(length) != 0 || *block.add(length + 1) != 0 } {
        length += 1;
    }
    // SAFETY: the first `length + 1` units were read above.
    unsafe { std::slice::from_raw_parts(block, length + 1) }
}

/// Splits an environment block's null-separated `NAME=value` strings into
/// names and values. Entries whose name starts with `=`, which hold the
/// current folder of each drive, are left out.
fn parse_environment(units: &[u16]) -> Vec<(OsString, OsString)> {
    units
        .split(|&unit| unit == 0)
        .filter(|entry| entry.first().is_some_and(|&unit| unit != u16::from(b'=')))
        .filter_map(|entry| {
            let equals = entry.iter().position(|&unit| unit == u16::from(b'='))?;
            Some((
                OsString::from_wide(&entry[..equals]),
                OsString::from_wide(&entry[equals + 1..]),
            ))
        })
        .collect()
}

/// The running listener's window, if there is one.
fn find(class: PCWSTR) -> Option<HWND> {
    // SAFETY: the class name is live and null-terminated.
    unsafe { FindWindowExW(Some(HWND_MESSAGE), None, class, PCWSTR::null()) }.ok()
}

/// Closes the running listener and waits for its process to exit, so that
/// its executable can be replaced or deleted. Reports whether one was
/// running.
pub fn stop(class: PCWSTR) -> Result<bool, String> {
    let Some(hwnd) = find(class) else {
        return Ok(false);
    };
    let mut id = 0;
    // SAFETY: the pointer is to a live local; a window that has closed
    // meanwhile gives no process.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut id)) };
    // SAFETY: no pointers. A process that has exited meanwhile can't be
    // opened, and needs no waiting for.
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, id) }.ok();
    // SAFETY: no pointers; a window that has closed meanwhile fails harmlessly.
    let _ = unsafe { PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    let Some(process) = process else {
        return Ok(true);
    };
    // A listener in this process can't exit while it waits, so only one in
    // another process is waited for.
    let exited = id == std::process::id()
        // SAFETY: the process handle is live.
        || unsafe { WaitForSingleObject(process, STOP_TIMEOUT) } == WAIT_OBJECT_0;
    // SAFETY: the handle was opened above and is not used again.
    let _ = unsafe { CloseHandle(process) };
    if exited {
        Ok(true)
    } else {
        Err("The running listener did not exit.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn an_environment_block_is_split_into_names_and_values() {
        let block = wide("PATH=C:\\Windows;C:\\Tools\0=C:=C:\\Src\0EMPTY=\0X=a=b\0\0");
        assert_eq!(
            parse_environment(&block),
            [
                ("PATH".into(), "C:\\Windows;C:\\Tools".into()),
                ("EMPTY".into(), "".into()),
                ("X".into(), "a=b".into()),
            ]
        );
        // SAFETY: the block ends with two nulls and outlives the slice.
        let units = unsafe { block_units(block.as_ptr()) };
        assert_eq!(units, &block[..block.len() - 1]);
        let empty = [0u16, 0];
        // SAFETY: as above.
        assert_eq!(unsafe { block_units(empty.as_ptr()) }, &[0]);
    }

    #[test]
    fn the_users_environment_is_read() {
        let variables = environment().unwrap();
        assert!(
            variables
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("Path"))
        );
    }

    #[test]
    fn a_running_listener_is_found_and_stopped() {
        const TEST_CLASS: PCWSTR = w!("Launcher listener test");
        assert_eq!(stop(TEST_CLASS), Ok(false));
        let (ready, created) = std::sync::mpsc::channel();
        let listener = std::thread::spawn(move || {
            create(TEST_CLASS).unwrap();
            ready.send(()).unwrap();
            pump();
        });
        created.recv().unwrap();
        assert!(find(TEST_CLASS).is_some());
        assert_eq!(stop(TEST_CLASS), Ok(true));
        listener.join().unwrap();
        assert!(find(TEST_CLASS).is_none());
    }
}
