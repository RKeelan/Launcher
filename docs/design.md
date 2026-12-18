# Design

Launcher is a small Windows app for starting a program with arguments from the keyboard, such as VS Code in a given folder: press the Windows key, type "launch", pick the program, then pick the arguments from a list sorted by how recently they were used.

It is written in Rust against the Win32 API directly, with no GUI framework. It is a cold-started, single-window executable: a hotkey or the Start menu runs it, it shows a borderless window in the centre of the screen, and it exits as soon as it has started the program.

## Requirements

* Start it with Ctrl+Alt+L, or from the Start menu by typing "launch". The window appears centred on the monitor holding the mouse cursor, with no frame, and has the keyboard focus.
* The window has one input line. It starts with the program name, completed from those in the settings file. Tab accepts the completion and moves on to the program's first argument, in the same line.
* A program takes any number of arguments, each completed from its own history, most recent first. A path argument also completes from the file system. Tab accepts each argument and moves on to the next.
* Enter starts the program and closes the window. Escape, or clicking outside the window, closes it without starting anything.
* Every wait is under 100 ms: the window appearing, each keystroke's suggestions, and the window closing after Enter.
* The programs are listed in a JSON settings file, which the user fills in.

## Language and toolkit

Rust with the `windows` crate gives native code with no runtime to start. The alternatives each cost too much time before the first frame:

* C# with Native AOT starts quickly, but WinForms and WPF don't support AOT compilation well, and WinUI 3 takes hundreds of milliseconds to show a window. Raw Win32 from C# gives up most of what C# offers.
* Tauri, Electron and anything else on WebView2 take 200 ms or more to start the web view.
* Python's interpreter alone takes about as long as the whole budget, before any GUI library is imported.
* GUI frameworks in Rust (egui, iced, Slint) start a GPU context or a font system of their own, which costs tens to hundreds of milliseconds and buys nothing for one text field and a list.

C++ would be as fast as Rust, but nothing in the project benefits from it.

## Architecture

### Start-up

The launcher's window is not resident: each use starts a new process. A resident process with a hidden window would show itself faster, but would hold the settings, history and window state between uses, and the cold start is already well inside the budget. Only the hotkey listener (see below) stays running, and it holds no state.

What keeps the cold start short:

* A release build with LTO, `panic = "abort"`, and the C runtime linked statically, so no `vcruntime` DLL is loaded.
* No argument parser and no logging framework at start-up. The only work before the first paint is reading two small JSON files and creating the window.
* GDI for drawing, with ClearType text. Direct2D creates a Direct3D device behind its render target, which costs more than the whole frame is worth here: on a test machine, creating the render target took about 200 ms, against about 28 ms from process creation to GDI's first frame, and DirectWrite's text is not noticeably better at this size.
* A per-monitor DPI-aware manifest (PerMonitorV2), so Windows doesn't scale the window as a bitmap.

The expected time from process start to the first painted frame is 30–50 ms, and from a keystroke to the repainted list well under a frame.

The part of the Start-menu path the launcher doesn't control is Windows Search, between typing "launch" and the shortcut being offered. The hotkey bypasses it.

### Hotkey

`launcher listen` runs the hotkey listener: a process with a message-only window that registers Ctrl+Alt+L with `RegisterHotKey` and, on each press, starts a new launcher from its own executable. Receiving the hotkey lets the listener take the foreground, and it passes that on with `AllowSetForegroundWindow` so the launcher's window can take it. The launcher is started with the environment `CreateEnvironmentBlock` builds from the registry, not the listener's own, which is fixed when the user signs in, so a variable changed since then, such as `PATH` after installing a program, reaches the programs the launcher starts.

A shortcut key on the Start-menu shortcut would need no resident process, since Explorer watches for those keys, but Explorer takes seconds to act on one, which defeats the purpose. A Win+ key would also need `RegisterHotKey`, and Ctrl+Alt+L is less likely to be taken by Windows.

A second listener finds the first by its window class and exits. If another program already holds Ctrl+Alt+L, the listener reports it in a message box and exits. Explorer is one such program when an earlier version of the launcher is installed, whose shortcut has the key Ctrl+Alt+L: Explorer keeps the key after the shortcut is rewritten without it, until Explorer restarts or the user signs in again.

### Window

* A `WS_POPUP` window with `WS_EX_TOOLWINDOW`, so it has no frame and no taskbar button. DWM gives it Windows 11's rounded corners and a shadow.
* Centred on the work area of the monitor holding the mouse cursor.
* Losing activation (`WM_ACTIVATE` with `WA_INACTIVE`) closes it, which handles clicking elsewhere and Alt+Tab.
* It follows the system's light or dark setting.

### Input and completion

The input line is drawn by the launcher rather than being a Win32 `EDIT` control, because it is split into segments and completes inline. The first segment is the program name, in the accent colour; each argument follows in a segment of its own, after a thin vertical divider. The rest of the top suggestion appears as grey text after the caret, which is always at the end of the current segment. A list of up to about eight suggestions for the current segment sits below the line, headed by the argument's name and position, such as "Destination, argument 2 of 3".

* Tab accepts the current segment and moves to the next argument, drawing a divider. It takes the selected suggestion if that starts with the typed text or was chosen with Up or Down, and otherwise the text as typed. In the last argument, Tab accepts it and stays.
* Shift+Tab, or Backspace in an empty segment, goes back one segment. Accepting a different program clears the arguments; accepting the same one again keeps them.
* Up and Down move through the list, and Right accepts the grey completion. Enter starts the program with the arguments as they stand: in the program segment it takes the program Tab would, and in an argument it takes a suggestion only if it was selected with Up or Down, so a typed value is never replaced by a completion the user didn't pick. Escape closes. Ctrl+Backspace deletes a word or path component, and Ctrl+V pastes.
* As the line fills, the segments other than the current one are shortened so that it keeps its full text: first a path to its last component behind an ellipsis, so `D:\Projects\Notes` becomes `…\Notes`, then any segment to its last few characters. The current segment is shortened, keeping its end, only when nothing else is left to shorten.
* Program names are matched case-insensitively by prefix, then by substring, and ranked by when the program was last started.
* Arguments are matched by prefix and by substring of any path component, so "notes" finds `D:\Projects\Notes`, and ranked by recency. Each argument of each program has its own history, so a copy's source and destination are suggested separately.
* For a path argument, once the text looks like a path (it has a separator, a drive letter or a leading `~`), the entries of the directory typed so far are added after the history matches. Directories are listed on a worker thread and the results posted back to the window, so a slow drive, such as a network share, never delays a keystroke. A typed `~` expands to the user's profile.

History is small (hundreds of entries at most), so matching is a linear scan on every keystroke; nothing needs an index.

### Starting the program

The program is started with `CreateProcessW`, in the user's profile folder, and the launcher exits without waiting for it. `CreateProcessW` looks for an executable named without a folder in the system folders and on `PATH`, so a bare name such as `notepad.exe` works. Each settings entry names an executable rather than a shell command, so VS Code is started as `Code.exe` and not through `code.cmd`, which would open a console window and start `cmd.exe` first. An entry can opt into `ShellExecuteExW` instead, for documents, URLs and Store apps.

The program is started while the launcher still has the foreground, so Windows lets the program take it. Then the window is hidden, and only then is the history read again and written, so the user sees the window close at once, and a second launcher that closed in the meantime keeps its entry. If the program can't be started, a message box says why.

### Settings and history

Settings are in `%APPDATA%\Launcher\settings.json`. If it doesn't exist, it is created with no programs, and the list says to add them there. An entry for VS Code looks like this:

```json
{
  "programs": [
    {
      "name": "code",
      "path": "%LOCALAPPDATA%\\Programs\\Microsoft VS Code\\Code.exe",
      "arguments": [
        { "name": "Folder", "kind": "path" }
      ],
      "commandLine": "{Folder}"
    }
  ]
}
```

A program with several arguments lists them in the order they are typed:

```json
{
  "name": "Robocopy",
  "path": "%SystemRoot%\\System32\\robocopy.exe",
  "arguments": [
    { "name": "Source", "kind": "path" },
    { "name": "Destination", "kind": "path" },
    { "name": "Options", "kind": "text" }
  ],
  "commandLine": "{Source} {Destination} {Options}"
}
```

* `path` may use environment variables.
* `arguments` lists the argument slots in order. Each has a `name`, shown above the suggestion list and used in the command line, and a `kind`: `path` (history and file system) or `text` (history only). A program with no arguments starts at once on Enter from the program name.
* `commandLine` is the command-line template. Each `{name}` is replaced by that argument: a path quoted if needed, text as typed, so one text argument can hold several options. An empty argument is replaced by nothing. The template allows fixed flags, such as `--new-window {Folder}`. Without a template, the arguments are passed in order.
* `shell`, if `true`, starts the program with `ShellExecuteExW`, so `path` can be a document, a URL or a protocol such as `ms-settings:`.
* Program names must be unique, ignoring case, and so must each program's argument names. A settings file that can't be read, or breaks these rules, is reported in a message box and the launcher exits.

History is in `%LOCALAPPDATA%\Launcher\history.json`: for each program, when it was last started, and for each of its arguments, the values used with the time each was last used, in seconds since 1970:

```json
{
  "programs": {
    "code": {
      "lastUsed": 1797000100,
      "arguments": {
        "Folder": {
          "C:\\Src\\launcher": 1797000100,
          "D:\\Projects\\Notes": 1797000040
        }
      }
    }
  }
}
```

Program and argument names are matched ignoring case, so changing only the case of a name in the settings keeps its history. Paths are stored with `~` expanded and compared case-insensitively, so one folder reached by two spellings is one entry. Each argument keeps its 500 most recent values. Writes go to a temporary file which is then renamed over the old one, so a crash can't leave the history empty. A history file that can't be read leaves the suggestions empty and is not overwritten.

Setting the environment variable `LAUNCHER_DATA` to a folder makes the launcher read and write both files there instead. The repository's `samples` folder holds sample settings and history, which the tests and `tools/measure-startup.ps1` use.

A later addition could seed VS Code's history from its own list of recent folders, which it keeps in an SQLite database under `%APPDATA%\Code\User\globalStorage`. Reading that at start-up would cost time, so it would be an import command rather than something done on every run.

### Installation

`launcher install` copies the executable to `%LOCALAPPDATA%\Programs\Launcher` and adds a Start-menu shortcut named Launcher, which is what Windows Search matches when "launch" is typed. It sets the default value of `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\App Paths\launcher.exe` to the installed executable, so typing "launcher" in the Run dialog (Win+R) starts it. It adds a value named Launcher to `HKEY_CURRENT_USER\Software\Microsoft\Windows\CurrentVersion\Run` that starts the hotkey listener at sign-in, and starts the listener. A listener already running is stopped first, by closing its window and waiting for its process to exit, so its executable can be replaced. `launcher uninstall` stops the listener and removes the rest, and leaves the settings and history. The launcher reads only its first argument, looking for `install`, `uninstall` or `listen`; the first two report their result in a message box.

Windows can't delete a running executable, so when `launcher uninstall` is run from the installed copy, it starts a hidden PowerShell that waits for the launcher to exit and then deletes the executable and its folder. `MoveFileExW` with `MOVEFILE_DELAY_UNTIL_REBOOT` would avoid PowerShell, but needs administrator rights, which a per-user install shouldn't ask for.

## Plan

* Spike: a window that opens, draws a text field and a list of fifty strings, and closes on Escape. Measure from process creation to the end of the first `WM_PAINT`, cold and warm, with GDI and with Direct2D, and the keystroke-to-paint time. Go on if the cold figure is under 100 ms with room to spare.
* Settings, the program segment and starting a program.
* The argument segments with history.
* File-system completion on the worker thread.
* Install and uninstall, and a release on GitHub.
