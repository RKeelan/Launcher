# AGENTS.md

Launcher is a keyboard launcher for Windows, written in Rust as a native Win32 program: it starts a program with arguments picked from that program's recent history. See README.md for what it does and how to build it, and docs/design.md for its requirements, architecture and plan.

## Commands

README.md's "Developing Launcher" lists the commands for building, testing, measuring coverage, formatting and linting. Before finishing a change, run `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` and the tests that cover it (`cargo test <name>`). CI runs all the tests and enforces the coverage check, `cargo llvm-cov --all-targets --fail-under-lines 75`.

Every `unsafe` block carries a `// SAFETY:` comment saying why it is sound; clippy enforces this.

## Public repository

This repository is public.

## Dependency Policy

All dependencies are pinned to exact versions in `Cargo.toml` (`windows = "0.101.0"`, not `windows = "0.101"`), and `Cargo.lock` is checked in. Do not use version ranges (`^`, `~`, `>=`, `*`). Dependabot handles upgrades.
