//! Starting a program: expanding its path, building its command line from the
//! template and the arguments, and handing it to Windows.

use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx,
};
use windows::Win32::System::Threading::{
    CreateProcessW, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::settings::{Kind, Program};

/// Replaces each `%NAME%` in `text` with the value `lookup` gives for it.
/// A name with no value is left as it is, as Windows does.
pub fn expand_variables(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let name = &after[..end];
        match (!name.is_empty()).then(|| lookup(name)).flatten() {
            Some(value) => {
                out.push_str(&value);
                rest = &after[end + 1..];
            }
            None => {
                // The closing % may open the next name.
                out.push('%');
                out.push_str(name);
                rest = &after[end..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Expands a leading `~` in a path to `home`.
pub fn expand_home(path: &str, home: Option<&str>) -> String {
    match (path.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with(['\\', '/']) => {
            format!("{home}{rest}")
        }
        _ => path.to_owned(),
    }
}

/// Quotes one command-line argument, if it needs it, so that
/// `CommandLineToArgvW` and the C runtime read it back unchanged.
pub fn quote(argument: &str) -> String {
    if !argument.is_empty() && !argument.contains([' ', '\t', '"']) {
        return argument.to_owned();
    }
    let mut out = String::with_capacity(argument.len() + 2);
    out.push('"');
    let mut backslashes = 0;
    for c in argument.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                out.push(c);
                backslashes = 0;
            }
        }
    }
    // Backslashes before the closing quote are doubled, so they don't
    // escape it.
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

/// The values to start `program` with, one per argument: paths trimmed and
/// with a leading `~` expanded, text as typed.
pub fn resolve(program: &Program, values: &[String], home: Option<&str>) -> Vec<String> {
    program
        .arguments
        .iter()
        .enumerate()
        .map(|(i, argument)| {
            let value = values.get(i).map_or("", String::as_str);
            match argument.kind {
                Kind::Path => expand_home(value.trim(), home),
                Kind::Text => value.to_owned(),
            }
        })
        .collect()
}

/// The program's arguments as one string: its template with each `{name}`
/// replaced by that argument's value, a path quoted if it needs it and text
/// as typed. An empty value is replaced by nothing, and a name that is not
/// one of the program's arguments is left as it is.
pub fn arguments(program: &Program, values: &[String]) -> String {
    let template = program.command_line();
    let mut out = String::with_capacity(template.len());
    let mut rest = template.as_str();
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let found = after.find('}').and_then(|end| {
            let name = &after[..end];
            let i = program
                .arguments
                .iter()
                .position(|a| a.name.eq_ignore_ascii_case(name))?;
            Some((i, end))
        });
        match found {
            Some((i, end)) => {
                let value = values.get(i).map_or("", String::as_str);
                match program.arguments[i].kind {
                    Kind::Path if !value.is_empty() => out.push_str(&quote(value)),
                    _ => out.push_str(value),
                }
                rest = &after[end + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.trim().to_owned()
}

/// Starts `program` with `values`, as [`resolve`] gives them, in the user's
/// profile folder, without waiting for it.
pub fn start(program: &Program, values: &[String]) -> windows::core::Result<()> {
    let file = expand_variables(&program.path, &|name| std::env::var(name).ok());
    let parameters = arguments(program, values);
    let folder = std::env::var("USERPROFILE").ok().map(HSTRING::from);
    let folder_ptr = folder
        .as_ref()
        .map_or(PCWSTR::null(), |f| PCWSTR(f.as_ptr()));
    // The launcher has the foreground, having had the last input; this lets
    // the program take it, even if a process the program starts shows the
    // window, as with a document opened by its application.
    // SAFETY: a plain value. Failure leaves the program in the background.
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if program.shell {
        // ShellExecuteExW may use COM. A failure here, as when COM was
        // already started on this thread, leaves it usable.
        // SAFETY: no reserved pointer.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let file = HSTRING::from(file);
        let parameters = HSTRING::from(parameters);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // The launcher exits straight after, so the call must finish
            // its work before returning.
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpFile: PCWSTR(file.as_ptr()),
            lpParameters: PCWSTR(parameters.as_ptr()),
            lpDirectory: folder_ptr,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        // SAFETY: the structure and the strings it points to are live.
        unsafe { ShellExecuteExW(&mut info) }
    } else {
        let line = if parameters.is_empty() {
            quote(&file)
        } else {
            format!("{} {parameters}", quote(&file))
        };
        let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        // SAFETY: the command line is a writable, null-terminated buffer, as
        // CreateProcessW requires, and the other pointers are to live locals
        // or null. With no application name, an executable named without a
        // folder is looked for in the system folders and on PATH.
        unsafe {
            CreateProcessW(
                None,
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                PROCESS_CREATION_FLAGS(0),
                None,
                folder_ptr,
                &startup,
                &mut process,
            )?;
            let _ = CloseHandle(process.hThread);
            let _ = CloseHandle(process.hProcess);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Settings;

    fn settings() -> Settings {
        Settings::parse(
            r#"{"programs": [
                {"name": "Robocopy", "path": "robocopy.exe", "arguments": [
                    {"name": "Source", "kind": "path"},
                    {"name": "Destination", "kind": "path"},
                    {"name": "Options", "kind": "text"}
                ]},
                {"name": "Code", "path": "code.exe",
                 "arguments": [{"name": "Folder", "kind": "path"}],
                 "commandLine": "--new-window {folder} {Other} {"}
            ]}"#,
        )
        .unwrap()
    }

    #[test]
    fn variables_are_expanded() {
        let lookup = |name: &str| match name {
            "LOCALAPPDATA" => Some(r"C:\Users\A\AppData\Local".to_owned()),
            "X" => Some("x".to_owned()),
            _ => None,
        };
        assert_eq!(
            expand_variables(r"%LOCALAPPDATA%\Programs\Code.exe", &lookup),
            r"C:\Users\A\AppData\Local\Programs\Code.exe"
        );
        assert_eq!(expand_variables("%NONE%%X%", &lookup), "%NONE%x");
        assert_eq!(expand_variables("100% %X", &lookup), "100% %X");
        assert_eq!(expand_variables("%%X%", &lookup), "%x");
        assert_eq!(expand_variables("plain", &lookup), "plain");
    }

    #[test]
    fn a_leading_tilde_is_the_home_folder() {
        let home = Some(r"C:\Users\A");
        assert_eq!(expand_home(r"~\Src", home), r"C:\Users\A\Src");
        assert_eq!(expand_home("~/Src", home), r"C:\Users\A/Src");
        assert_eq!(expand_home("~", home), r"C:\Users\A");
        assert_eq!(expand_home("~Src", home), "~Src");
        assert_eq!(expand_home(r"C:\~", home), r"C:\~");
        assert_eq!(expand_home(r"~\Src", None), r"~\Src");
    }

    #[test]
    fn arguments_are_quoted_only_when_needed() {
        assert_eq!(quote(r"C:\Src"), r"C:\Src");
        assert_eq!(quote(""), r#""""#);
        assert_eq!(quote(r"C:\My Files"), r#""C:\My Files""#);
        assert_eq!(quote(r"C:\My Files\"), r#""C:\My Files\\""#);
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn the_template_is_filled_in() {
        let settings = settings();
        let robocopy = &settings.programs[0];
        let values = resolve(
            robocopy,
            &[" ~\\Src ".into(), r"\\nas\My Backups".into()],
            Some(r"C:\Users\A"),
        );
        assert_eq!(values, [r"C:\Users\A\Src", r"\\nas\My Backups", ""]);
        assert_eq!(
            arguments(robocopy, &values),
            r#"C:\Users\A\Src "\\nas\My Backups""#
        );
        let values = [r"C:\A".into(), r"C:\B".into(), "/MIR /R:1".into()];
        assert_eq!(arguments(robocopy, &values), r"C:\A C:\B /MIR /R:1");

        let code = &settings.programs[1];
        assert_eq!(
            arguments(code, &[r"D:\Notes".into()]),
            r"--new-window D:\Notes {Other} {"
        );
    }

    #[test]
    fn a_missing_program_is_an_error() {
        let settings = Settings::parse(
            r#"{"programs": [
                {"name": "Missing", "path": "%SystemRoot%\\no-such-program.exe"},
                {"name": "Missing document", "path": "C:\\no-such-folder\\file.txt", "shell": true}
            ]}"#,
        )
        .unwrap();
        assert!(start(&settings.programs[0], &[]).is_err());
        assert!(start(&settings.programs[1], &[]).is_err());
    }

    #[test]
    fn a_program_is_started() {
        let settings = Settings::parse(
            r#"{"programs": [{"name": "Command Prompt", "path": "%SystemRoot%\\System32\\cmd.exe",
                "arguments": [{"name": "Command", "kind": "text"}]}]}"#,
        )
        .unwrap();
        start(&settings.programs[0], &["/c rem".into()]).unwrap();
    }
}
