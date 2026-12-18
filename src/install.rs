//! `launcher install` and `launcher uninstall`: copying the executable to the
//! user's programs folder, adding a Start-menu shortcut and an App Paths entry
//! for it, starting the hotkey listener and having Windows start it at
//! sign-in, and removing them all. Settings and history are left in place.

use std::ffi::OsString;
use std::io::ErrorKind;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::{fs, io};

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, IPersistFile,
};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegDeleteTreeW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MESSAGEBOX_STYLE, MessageBoxW,
};
use windows::core::{HSTRING, Interface, PCWSTR, w};

use crate::listen;

/// The per-user App Paths key, under `HKEY_CURRENT_USER`, whose default value
/// is the installed executable, so the Run dialog (Win+R) finds "launcher".
const APP_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\launcher.exe";

/// The key, under `HKEY_CURRENT_USER`, of the programs Windows starts at
/// sign-in.
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// The name of the launcher's value under [`RUN`].
const RUN_VALUE: &str = "Launcher";

/// The command line that starts the listener from `target`.
fn listen_command(target: &Path) -> String {
    format!("\"{}\" listen", target.display())
}

/// Where the launcher is installed.
#[derive(Debug, PartialEq, Eq)]
pub struct Locations {
    /// `%LOCALAPPDATA%\Programs\Launcher`, which holds the executable.
    pub folder: PathBuf,
    /// The Start-menu shortcut: `%APPDATA%\Microsoft\Windows\Start
    /// Menu\Programs\Launcher.lnk`.
    pub shortcut: PathBuf,
}

impl Locations {
    pub fn from_env() -> Result<Self, String> {
        Self::new(&|name| std::env::var_os(name))
    }

    fn new(variable: &dyn Fn(&str) -> Option<OsString>) -> Result<Self, String> {
        let folder = |name| {
            variable(name)
                .map(PathBuf::from)
                .ok_or_else(|| format!("%{name}% is not set."))
        };
        Ok(Locations {
            folder: folder("LOCALAPPDATA")?.join(r"Programs\Launcher"),
            shortcut: folder("APPDATA")?
                .join(r"Microsoft\Windows\Start Menu\Programs\Launcher.lnk"),
        })
    }

    /// The installed executable.
    pub fn executable(&self) -> PathBuf {
        self.folder.join("launcher.exe")
    }
}

/// What installing does beyond copying and deleting files, so tests can stand
/// in for it.
pub trait System {
    /// Creates a shortcut at `shortcut` that starts `target`.
    fn create_shortcut(&self, target: &Path, shortcut: &Path) -> Result<(), String>;
    /// Adds the App Paths entry for `target`.
    fn register(&self, target: &Path) -> Result<(), String>;
    /// Removes the App Paths entry, reporting whether it was there.
    fn unregister(&self) -> Result<bool, String>;
    /// Has Windows start the listener from `target` at sign-in.
    fn start_at_sign_in(&self, target: &Path) -> Result<(), String>;
    /// Stops Windows starting the listener at sign-in, reporting whether it
    /// did.
    fn stop_starting_at_sign_in(&self) -> Result<bool, String>;
    /// Starts the listener from `target`.
    fn start_listener(&self, target: &Path) -> Result<(), String>;
    /// Stops the running listener and waits for it to exit, reporting whether
    /// one was running.
    fn stop_listener(&self) -> Result<bool, String>;
    /// Deletes `executable`, and `folder` if that leaves it empty, once this
    /// process has exited.
    fn delete_after_exit(&self, executable: &Path, folder: &Path) -> io::Result<()>;
}

/// Whether `a` and `b` name the same existing file.
fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Copies `current`, the running executable, into `locations.folder`, unless
/// it is already the installed copy, adds the shortcut and the App Paths
/// entry for it, and starts the listener, now and at sign-in. A listener
/// already running is stopped first, so its executable can be replaced.
pub fn install(current: &Path, locations: &Locations, system: &dyn System) -> Result<(), String> {
    system.stop_listener()?;
    let target = locations.executable();
    fs::create_dir_all(&locations.folder)
        .map_err(|e| format!("Could not create {}: {e}", locations.folder.display()))?;
    if !same_file(current, &target) {
        fs::copy(current, &target).map_err(|e| {
            format!(
                "Could not copy {} to {}: {e}",
                current.display(),
                target.display()
            )
        })?;
    }
    if let Some(parent) = locations.shortcut.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    system.create_shortcut(&target, &locations.shortcut)?;
    system.register(&target)?;
    system.start_at_sign_in(&target)?;
    system.start_listener(&target)
}

/// What uninstalling found.
#[derive(Debug, PartialEq, Eq)]
pub enum Uninstalled {
    Removed,
    NotInstalled,
}

/// Removes a file, reporting whether it was there.
fn remove(path: &Path) -> Result<bool, String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Could not remove {}: {e}", path.display())),
    }
}

/// Stops the listener, and removes its start at sign-in, the App Paths entry,
/// the shortcut and the installed executable, and the folder if that leaves
/// it empty. When `current`, the running executable, is the installed one, it
/// can't be deleted while it runs, so it and its folder are deleted once the
/// launcher has exited.
pub fn uninstall(
    current: &Path,
    locations: &Locations,
    system: &dyn System,
) -> Result<Uninstalled, String> {
    let had_listener = system.stop_listener()?;
    let had_start = system.stop_starting_at_sign_in()?;
    let had_entry = system.unregister()?;
    let had_shortcut = remove(&locations.shortcut)?;
    let target = locations.executable();
    let had_executable = if same_file(current, &target) {
        system
            .delete_after_exit(&target, &locations.folder)
            .map_err(|e| format!("Could not remove {}: {e}", target.display()))?;
        true
    } else {
        let removed = remove(&target)?;
        // Fails, leaving the folder, if anything else is in it.
        let _ = fs::remove_dir(&locations.folder);
        removed
    };
    Ok(
        if had_listener || had_start || had_entry || had_shortcut || had_executable {
            Uninstalled::Removed
        } else {
            Uninstalled::NotInstalled
        },
    )
}

/// Quotes `text` as a PowerShell literal string.
fn powershell_literal(text: &Path) -> String {
    format!("'{}'", text.display().to_string().replace('\'', "''"))
}

/// The PowerShell command that waits for process `id` to exit, then deletes
/// `executable`, and `folder` if that leaves it empty.
fn deferred_deletion(id: u32, executable: &Path, folder: &Path) -> String {
    let executable = powershell_literal(executable);
    let folder = powershell_literal(folder);
    format!(
        "Wait-Process -Id {id} -ErrorAction SilentlyContinue; \
         Remove-Item -LiteralPath {executable} -Force; \
         if (-not (Get-ChildItem -LiteralPath {folder} -Force)) {{ Remove-Item -LiteralPath {folder} }}"
    )
}

/// The real Start menu, registry and processes.
struct Windows {
    /// The App Paths key under `HKEY_CURRENT_USER`.
    app_path: &'static str,
    /// The key under `HKEY_CURRENT_USER` of the programs started at sign-in.
    run: &'static str,
    /// The class of the listener's window.
    listener: PCWSTR,
}

impl System for Windows {
    fn create_shortcut(&self, target: &Path, shortcut: &Path) -> Result<(), String> {
        let fail = |e: windows::core::Error| {
            format!("Could not create the shortcut {}: {e}", shortcut.display())
        };
        // A failure here, as when COM was already started on this thread,
        // leaves it usable.
        // SAFETY: no reserved pointer.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        // SAFETY: ShellLink's class implements IShellLinkW, and there is no
        // outer object.
        let link: IShellLinkW =
            unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER) }.map_err(fail)?;
        // SAFETY: the strings are live and null-terminated for each call.
        unsafe {
            link.SetPath(&HSTRING::from(target.as_os_str()))
                .map_err(fail)?;
            if let Some(folder) = target.parent() {
                link.SetWorkingDirectory(&HSTRING::from(folder.as_os_str()))
                    .map_err(fail)?;
            }
            link.cast::<IPersistFile>()
                .and_then(|file| file.Save(&HSTRING::from(shortcut.as_os_str()), true))
                .map_err(fail)
        }
    }

    fn register(&self, target: &Path) -> Result<(), String> {
        set_string(self.app_path, None, target.as_os_str())
    }

    fn unregister(&self) -> Result<bool, String> {
        // SAFETY: the key name is live and null-terminated.
        let error = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(self.app_path)) };
        registry_result(error, self.app_path)
    }

    fn start_at_sign_in(&self, target: &Path) -> Result<(), String> {
        set_string(self.run, Some(RUN_VALUE), listen_command(target).as_ref())
    }

    fn stop_starting_at_sign_in(&self) -> Result<bool, String> {
        // SAFETY: the key and value names are live and null-terminated.
        let error = unsafe {
            RegDeleteKeyValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(self.run),
                &HSTRING::from(RUN_VALUE),
            )
        };
        registry_result(error, self.run)
    }

    fn start_listener(&self, target: &Path) -> Result<(), String> {
        std::process::Command::new(target)
            .arg("listen")
            .spawn()
            .map(drop)
            .map_err(|e| format!("Could not start the listener: {e}"))
    }

    fn stop_listener(&self) -> Result<bool, String> {
        listen::stop(self.listener)
    }

    /// Starts a hidden PowerShell that does the deleting. Windows can't delete
    /// a running executable, and `MoveFileExW` with
    /// `MOVEFILE_DELAY_UNTIL_REBOOT` needs administrator rights.
    fn delete_after_exit(&self, executable: &Path, folder: &Path) -> io::Result<()> {
        std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(deferred_deletion(std::process::id(), executable, folder))
            .creation_flags(CREATE_NO_WINDOW.0)
            .spawn()
            .map(drop)
    }
}

/// Sets the string value `name` of `key`, under `HKEY_CURRENT_USER`, or its
/// default value if `name` is `None`, creating the key if needed.
fn set_string(key: &str, name: Option<&str>, data: &std::ffi::OsStr) -> Result<(), String> {
    let data: Vec<u16> = data.encode_wide().chain([0]).collect();
    let name = name.map(HSTRING::from);
    let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
    // SAFETY: the key and value names are live and null-terminated or null,
    // and the data is a live, null-terminated string whose size in bytes is
    // passed with it.
    let error = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            &HSTRING::from(key),
            name,
            REG_SZ.0,
            Some(data.as_ptr().cast()),
            (data.len() * size_of::<u16>()) as u32,
        )
    };
    registry_result(error, key).map(drop)
}

/// Whether a registry call on `key` found it, or the error it gave.
fn registry_result(error: WIN32_ERROR, key: &str) -> Result<bool, String> {
    match error {
        ERROR_SUCCESS => Ok(true),
        ERROR_FILE_NOT_FOUND => Ok(false),
        e => Err(format!(
            "Could not change HKEY_CURRENT_USER\\{key}: {}",
            windows::core::Error::from(e.to_hresult()).message()
        )),
    }
}

fn show(text: &str, icon: MESSAGEBOX_STYLE) {
    let text = HSTRING::from(text);
    // SAFETY: the strings are live and null-terminated.
    unsafe { MessageBoxW(None, &text, w!("Launcher"), MB_OK | icon) };
}

fn locations_and_executable() -> Result<(Locations, PathBuf), String> {
    let current = std::env::current_exe()
        .map_err(|e| format!("Could not find the running executable: {e}"))?;
    Ok((Locations::from_env()?, current))
}

const WINDOWS: Windows = Windows {
    app_path: APP_PATH,
    run: RUN,
    listener: listen::CLASS,
};

/// `launcher install`, reporting the result in a message box.
pub fn run_install() {
    let result = locations_and_executable()
        .and_then(|(locations, current)| install(&current, &locations, &WINDOWS));
    match result {
        Ok(()) => show(
            "Launcher installed. Press Ctrl+Alt+L to open it.",
            MB_ICONINFORMATION,
        ),
        Err(e) => show(&format!("Install failed: {e}"), MB_ICONERROR),
    }
}

/// `launcher uninstall`, reporting the result in a message box.
pub fn run_uninstall() {
    let result = locations_and_executable()
        .and_then(|(locations, current)| uninstall(&current, &locations, &WINDOWS));
    match result {
        Ok(Uninstalled::Removed) => show("Launcher uninstalled.", MB_ICONINFORMATION),
        Ok(Uninstalled::NotInstalled) => show("Launcher is not installed.", MB_ICONINFORMATION),
        Err(e) => show(&format!("Uninstall failed: {e}"), MB_ICONERROR),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use windows::Win32::System::Com::STGM_READ;

    /// An empty folder of its own for each test.
    fn scratch(name: &str) -> PathBuf {
        let folder =
            std::env::temp_dir().join(format!("launcher-install-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn locations_in(folder: &Path) -> Locations {
        Locations::new(&|name| match name {
            "LOCALAPPDATA" => Some(folder.join("Local").into()),
            "APPDATA" => Some(folder.join("Roaming").into()),
            _ => None,
        })
        .unwrap()
    }

    /// A stand-in that writes the shortcut as a file holding the target's
    /// path, keeps the App Paths entry, the start at sign-in and the running
    /// listener in memory, and records deferred deletions.
    #[derive(Default)]
    struct Fake {
        registered: RefCell<Option<PathBuf>>,
        at_sign_in: RefCell<Option<PathBuf>>,
        listening: RefCell<Option<PathBuf>>,
        deferred: RefCell<Option<(PathBuf, PathBuf)>>,
        defer_fails: Cell<bool>,
    }

    impl System for Fake {
        fn create_shortcut(&self, target: &Path, shortcut: &Path) -> Result<(), String> {
            fs::write(shortcut, target.as_os_str().as_encoded_bytes()).map_err(|e| e.to_string())
        }
        fn register(&self, target: &Path) -> Result<(), String> {
            *self.registered.borrow_mut() = Some(target.to_owned());
            Ok(())
        }
        fn unregister(&self) -> Result<bool, String> {
            Ok(self.registered.borrow_mut().take().is_some())
        }
        fn start_at_sign_in(&self, target: &Path) -> Result<(), String> {
            *self.at_sign_in.borrow_mut() = Some(target.to_owned());
            Ok(())
        }
        fn stop_starting_at_sign_in(&self) -> Result<bool, String> {
            Ok(self.at_sign_in.borrow_mut().take().is_some())
        }
        fn start_listener(&self, target: &Path) -> Result<(), String> {
            *self.listening.borrow_mut() = Some(target.to_owned());
            Ok(())
        }
        fn stop_listener(&self) -> Result<bool, String> {
            Ok(self.listening.borrow_mut().take().is_some())
        }
        fn delete_after_exit(&self, executable: &Path, folder: &Path) -> io::Result<()> {
            if self.defer_fails.get() {
                return Err(io::Error::other("no"));
            }
            *self.deferred.borrow_mut() = Some((executable.to_owned(), folder.to_owned()));
            Ok(())
        }
    }

    #[test]
    fn the_locations_are_in_the_users_app_data() {
        let locations = Locations::new(&|name| match name {
            "APPDATA" => Some(r"C:\Users\A\AppData\Roaming".into()),
            "LOCALAPPDATA" => Some(r"C:\Users\A\AppData\Local".into()),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            locations.executable(),
            PathBuf::from(r"C:\Users\A\AppData\Local\Programs\Launcher\launcher.exe")
        );
        assert_eq!(
            locations.shortcut,
            PathBuf::from(
                r"C:\Users\A\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Launcher.lnk"
            )
        );
        assert_eq!(
            Locations::new(&|_| None),
            Err("%LOCALAPPDATA% is not set.".to_owned())
        );
        assert!(Locations::from_env().is_ok());
    }

    #[test]
    fn install_copies_the_executable_adds_the_shortcut_and_entry_and_starts_the_listener() {
        let folder = scratch("copy");
        let current = folder.join("downloaded.exe");
        fs::write(&current, b"program").unwrap();
        let locations = locations_in(&folder);
        let system = Fake::default();

        install(&current, &locations, &system).unwrap();
        assert_eq!(fs::read(locations.executable()).unwrap(), b"program");
        assert_eq!(
            fs::read_to_string(&locations.shortcut).unwrap(),
            locations.executable().display().to_string()
        );
        assert_eq!(*system.registered.borrow(), Some(locations.executable()));
        assert_eq!(*system.at_sign_in.borrow(), Some(locations.executable()));
        assert_eq!(*system.listening.borrow(), Some(locations.executable()));

        // Installing again, from the installed copy, keeps it.
        install(&locations.executable(), &locations, &system).unwrap();
        assert_eq!(fs::read(locations.executable()).unwrap(), b"program");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn install_reports_a_missing_executable() {
        let folder = scratch("missing");
        let error = install(
            &folder.join("absent.exe"),
            &locations_in(&folder),
            &Fake::default(),
        )
        .unwrap_err();
        assert!(error.starts_with("Could not copy"), "{error}");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn uninstall_removes_everything_install_added() {
        let folder = scratch("remove");
        let current = folder.join("downloaded.exe");
        fs::write(&current, b"program").unwrap();
        let locations = locations_in(&folder);
        let system = Fake::default();
        install(&current, &locations, &system).unwrap();

        assert_eq!(
            uninstall(&current, &locations, &system),
            Ok(Uninstalled::Removed)
        );
        assert!(!locations.shortcut.exists());
        assert!(!locations.folder.exists());
        assert!(system.registered.borrow().is_none());
        assert!(system.at_sign_in.borrow().is_none());
        assert!(system.listening.borrow().is_none());
        assert!(system.deferred.borrow().is_none());
        assert!(current.exists());
        assert_eq!(
            uninstall(&current, &locations, &system),
            Ok(Uninstalled::NotInstalled)
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn uninstall_defers_deleting_the_running_copy() {
        let folder = scratch("defer");
        let current = folder.join("downloaded.exe");
        fs::write(&current, b"program").unwrap();
        let locations = locations_in(&folder);
        let system = Fake::default();
        install(&current, &locations, &system).unwrap();

        assert_eq!(
            uninstall(&locations.executable(), &locations, &system),
            Ok(Uninstalled::Removed)
        );
        assert_eq!(
            *system.deferred.borrow(),
            Some((locations.executable(), locations.folder.clone()))
        );
        assert!(!locations.shortcut.exists());
        assert!(locations.executable().exists());

        system.defer_fails.set(true);
        let error = uninstall(&locations.executable(), &locations, &system).unwrap_err();
        assert!(error.starts_with("Could not remove"), "{error}");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_deferred_deletion_waits_for_the_process_and_quotes_paths() {
        let command = deferred_deletion(
            42,
            Path::new(r"C:\Users\O'Brien\launcher.exe"),
            Path::new(r"C:\Users\O'Brien"),
        );
        assert_eq!(
            command,
            "Wait-Process -Id 42 -ErrorAction SilentlyContinue; \
             Remove-Item -LiteralPath 'C:\\Users\\O''Brien\\launcher.exe' -Force; \
             if (-not (Get-ChildItem -LiteralPath 'C:\\Users\\O''Brien' -Force)) \
             { Remove-Item -LiteralPath 'C:\\Users\\O''Brien' }"
        );
    }

    #[test]
    fn a_shortcut_is_created() {
        let folder = scratch("shortcut");
        let target = folder.join("launcher.exe");
        fs::write(&target, b"program").unwrap();
        let shortcut = folder.join("Launcher.lnk");
        WINDOWS.create_shortcut(&target, &shortcut).unwrap();
        // SAFETY: COM was started on this thread by create_shortcut, ShellLink
        // implements IShellLinkW and IPersistFile, and the path is live and
        // null-terminated for the call.
        let hotkey = unsafe {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            link.cast::<IPersistFile>()
                .unwrap()
                .Load(&HSTRING::from(shortcut.as_os_str()), STGM_READ)
                .unwrap();
            link.GetHotkey().unwrap()
        };
        // No shortcut key, so Explorer doesn't start a second launcher when
        // the listener's Ctrl+Alt+L is pressed.
        assert_eq!(hotkey, 0);
        let error = WINDOWS
            .create_shortcut(&target, &folder.join(r"absent\Launcher.lnk"))
            .unwrap_err();
        assert!(
            error.starts_with("Could not create the shortcut"),
            "{error}"
        );
        let _ = fs::remove_dir_all(&folder);
    }

    /// The string value `name` of `key` under `HKEY_CURRENT_USER`, or its
    /// default value if `name` is `None`.
    fn read_string(key: &str, name: Option<&str>) -> Option<String> {
        let name = name.map(HSTRING::from);
        let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
        let mut buffer = [0u16; 260];
        let mut size = size_of_val(&buffer) as u32;
        // SAFETY: the strings are live and null-terminated or null, and the
        // buffer and its size in bytes are live locals.
        let error = unsafe {
            windows::Win32::System::Registry::RegGetValueW(
                HKEY_CURRENT_USER,
                &HSTRING::from(key),
                name,
                windows::Win32::System::Registry::RRF_RT_REG_SZ,
                None,
                Some(buffer.as_mut_ptr().cast()),
                Some(&mut size),
            )
        };
        (error == ERROR_SUCCESS)
            .then(|| String::from_utf16_lossy(&buffer[..size as usize / size_of::<u16>() - 1]))
    }

    #[test]
    fn the_registry_entries_are_added_and_removed() {
        // Keys and a listener class of the tests' own, so the real ones are
        // left alone.
        let system = Windows {
            app_path: r"Software\Launcher tests\App Paths\launcher.exe",
            run: r"Software\Launcher tests\Run",
            listener: w!("Launcher listener install test"),
        };
        let target = Path::new(r"C:\Programs\Launcher\launcher.exe");
        system.register(target).unwrap();
        assert_eq!(
            read_string(system.app_path, None).as_deref(),
            Some(r"C:\Programs\Launcher\launcher.exe")
        );
        assert_eq!(system.unregister(), Ok(true));
        assert_eq!(system.unregister(), Ok(false));

        system.start_at_sign_in(target).unwrap();
        assert_eq!(
            read_string(system.run, Some(RUN_VALUE)).as_deref(),
            Some(r#""C:\Programs\Launcher\launcher.exe" listen"#)
        );
        assert_eq!(system.stop_starting_at_sign_in(), Ok(true));
        assert_eq!(system.stop_starting_at_sign_in(), Ok(false));
        assert_eq!(read_string(system.run, Some(RUN_VALUE)), None);

        assert_eq!(system.stop_listener(), Ok(false));
        // SAFETY: the key name is live and null-terminated.
        let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, w!(r"Software\Launcher tests")) };
        assert!(registry_result(WIN32_ERROR(5), "Key").is_err());
    }
}
