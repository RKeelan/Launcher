# Launcher

[![CI](https://github.com/RKeelan/Launcher/actions/workflows/ci.yml/badge.svg)](https://github.com/RKeelan/Launcher/actions/workflows/ci.yml)

Launcher is a keyboard launcher for Windows. Press the Windows key, type "launch", pick a program, then pick its arguments from a list sorted by how recently they were used. For example, it opens VS Code in a folder used yesterday in a few keystrokes. It is built to open in under 100 ms, and it closes as soon as it has started the program.

The programs it offers are listed in `%APPDATA%\Launcher\settings.json`, which is created with no programs on first run; [docs/design.md](docs/design.md) describes its format, along with the rest of the design and the plan for building it.

Launcher is at an early stage. It does not yet complete paths from the file system, or install itself and add a Start-menu shortcut.

## Developing Launcher

Launcher is a native Win32 program written in Rust. Building it needs the stable Rust toolchain and the Windows SDK's resource compiler, which comes with the Visual Studio C++ build tools; measuring test coverage also needs [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov).

- `cargo build` builds it, and `cargo run` runs it. `cargo build --release` builds the optimized executable, with the C runtime linked statically.
- `cargo test` runs the tests.
- `cargo llvm-cov --all-targets --fail-under-lines 75` runs the tests and fails if they cover less than 75% of lines, as CI does.
- `cargo fmt` formats the code, and `cargo clippy --all-targets -- -D warnings` lints it.
- `cargo build --release --features direct2d` builds a version that draws with Direct2D and DirectWrite instead of GDI, for comparison.
- Setting the environment variable `LAUNCHER_DATA` to a folder makes the launcher read its settings and history there, such as the samples in `samples`.
- Setting the environment variable `LAUNCHER_TIMING=1` makes the launcher append its start-up and keystroke-to-paint times to `launcher-timing.log` in the temporary folder. `tools/measure-startup.ps1` builds the release executable, starts it repeatedly with timing on, and prints the minimum, median and 95th percentile of each measure; `Get-Help tools/measure-startup.ps1` describes its options.

CI runs on pull requests and on demand, on Windows.

## Licence

Launcher is released under the [MIT licence](LICENSE).
