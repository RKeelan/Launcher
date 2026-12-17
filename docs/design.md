# Design

Launcher is a small Windows app for starting a program with arguments from the keyboard, such as VS Code in a given folder: press the Windows key, type "launch", pick the program, then pick the arguments from a list sorted by how recently they were used.

It is written in Rust against the Win32 API directly, with no GUI framework. It is a cold-started, single-window executable: the Start menu runs it, it shows a borderless window in the centre of the screen, and it exits as soon as it has started the program.

## Requirements

* Start it from the Start menu by typing "launch". The window appears centred on the monitor holding the mouse cursor, with no frame, and has the keyboard focus.
* The first field completes a program name from those in the settings file. Tab accepts the completion and moves to the second field.
* The second field completes the arguments from the program's history, most recent first. For a program whose argument is a path, it also completes from the file system.
* Enter starts the program and closes the window. Escape, or clicking outside the window, closes it without starting anything.
* Every wait is under 100 ms: the window appearing, each keystroke's suggestions, and the window closing after Enter.
* The programs are listed in a JSON settings file.

## Language and toolkit

Rust with the `windows` crate gives native code with no runtime to start. The alternatives each cost too much time before the first frame:

* C# with Native AOT starts quickly, but WinForms and WPF don't support AOT compilation well, and WinUI 3 takes hundreds of milliseconds to show a window. Raw Win32 from C# gives up most of what C# offers.
* Tauri, Electron and anything else on WebView2 take 200 ms or more to start the web view.
* Python's interpreter alone takes about as long as the whole budget, before any GUI library is imported.
* GUI frameworks in Rust (egui, iced, Slint) start a GPU context or a font system of their own, which costs tens to hundreds of milliseconds and buys nothing for one text field and a list.

C++ would be as fast as Rust, but nothing in the project benefits from it.

## Architecture

### Start-up

The launcher is not resident. A resident process with a hidden window would show itself faster, but the Start menu starts a new process either way, so it would need a second small executable to wake it and would gain nothing. Cold start keeps one program and no background state.

What keeps the cold start short:

* A release build with LTO, `panic = "abort"`, and the C runtime linked statically, so no `vcruntime` DLL is loaded.
* No argument parser and no logging framework at start-up. The only work before the first paint is reading two small JSON files and creating the window.
* GDI for drawing, with ClearType text. Direct2D creates a Direct3D device behind its render target, which costs more than the whole frame is worth here. If GDI's text looks noticeably worse than DirectWrite's, Direct2D is measured instead.
* A per-monitor DPI-aware manifest (PerMonitorV2), so Windows doesn't scale the window as a bitmap.

The expected time from process start to the first painted frame is 30–50 ms, and from a keystroke to the repainted list well under a frame.

The part of the path the launcher doesn't control is Windows Search, between typing "launch" and the shortcut being offered. A global hotkey would bypass it, but needs a resident process, so it is left for later.

### Window

* A `WS_POPUP` window with `WS_EX_TOOLWINDOW`, so it has no frame and no taskbar button. DWM gives it Windows 11's rounded corners and a shadow.
* Centred on the work area of the monitor holding the mouse cursor.
* Losing activation (`WM_ACTIVATE` with `WA_INACTIVE`) closes it, which handles clicking elsewhere and Alt+Tab.
* It follows the system's light or dark setting.

### Input and completion

The two fields are drawn by the launcher rather than being Win32 `EDIT` controls, because the completion is shown inline: the rest of the top suggestion appears as grey text after the cursor, and Tab or Right at the end of the field accepts it. A list of up to about eight suggestions sits below the fields.

* Keys: Up and Down move through the list, Tab accepts and moves to the arguments, Shift+Tab goes back to the program, Enter starts the program with the selection, Escape closes. Ctrl+Backspace deletes a word, and Ctrl+V pastes.
* Program names are matched case-insensitively by prefix, then by substring, and ranked by when the program was last started.
* Arguments are matched by prefix and by substring of any path component, so "notes" finds `D:\Projects\Notes`, and ranked by recency.
* For a path argument, once the text looks like a path (it has a separator, a drive letter or a leading `~`), the entries of the directory typed so far are added after the history matches. Directories are listed on a worker thread and the results posted back to the window, so a slow drive, such as a network share, never delays a keystroke. A typed `~` expands to the user's profile.

History is small (hundreds of entries at most), so matching is a linear scan on every keystroke; nothing needs an index.

### Starting the program

The program is started with `CreateProcessW` and the launcher exits without waiting for it. Each settings entry names an executable rather than a shell command, so VS Code is started as `Code.exe` and not through `code.cmd`, which would open a console window and start `cmd.exe` first. An entry can opt into `ShellExecuteExW` instead, for documents, URLs and Store apps.

The window is hidden before the history is written, so the user sees it close at once.

### Settings and history

Settings are in `%APPDATA%\Launcher\settings.json`, which is created with an entry for VS Code on first run if it doesn't exist:

```json
{
  "programs": [
    {
      "name": "Code",
      "path": "%LOCALAPPDATA%\\Programs\\Microsoft VS Code\\Code.exe",
      "args": "{0}",
      "argument": "path"
    }
  ]
}
```

* `path` may use environment variables.
* `args` is the command-line template, with `{0}` replaced by the argument, quoted if needed. It allows fixed flags, such as `--new-window {0}`.
* `argument` is `path` (history and file system), `text` (history only) or `none` (starts the program at once on Enter from the first field).

History is in `%LOCALAPPDATA%\Launcher\history.json`: for each program, its arguments with the time each was last used. Paths are stored with `~` expanded and compared case-insensitively, so one folder reached by two spellings is one entry. Writes go to a temporary file which is then renamed over the old one, so a crash can't leave the history empty.

A later addition could seed VS Code's history from its own list of recent folders, which it keeps in an SQLite database under `%APPDATA%\Code\User\globalStorage`. Reading that at start-up would cost time, so it would be an import command rather than something done on every run.

### Installation

`launcher install` copies the executable to `%LOCALAPPDATA%\Programs\Launcher` and adds a Start-menu shortcut named Launcher, which is what Windows Search matches when "launch" is typed. `launcher uninstall` removes both.

## Plan

* Spike: a window that opens, draws a text field and a list of fifty strings, and closes on Escape. Measure from process creation to the end of the first `WM_PAINT`, cold and warm, with GDI and with Direct2D, and the keystroke-to-paint time. Go on if the cold figure is under 100 ms with room to spare.
* Settings, the program field and starting a program.
* The arguments field with history.
* File-system completion on the worker thread.
* Install and uninstall, and a release on GitHub.
