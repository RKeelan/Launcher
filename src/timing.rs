//! Timing instrumentation, on when the `LAUNCHER_TIMING` environment variable
//! is `1`.
//!
//! Start-up phases are measured in milliseconds from the moment Windows
//! created the process, so loading the executable and its libraries before
//! `main` counts too. Each keystroke is measured from the arrival of its first
//! message to the end of the paint that shows its effect. The results are
//! appended to `launcher-timing.log` in the temporary folder: the start-up line
//! as soon as the first frame is on screen, and the keystrokes when the window
//! closes.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::SystemInformation::GetSystemTimePreciseAsFileTime;
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId, GetProcessTimes};

/// The environment variable that turns timing on.
pub const VARIABLE: &str = "LAUNCHER_TIMING";

/// The renderer this build draws with, as the log names it.
pub const RENDERER: &str = if cfg!(feature = "direct2d") {
    "direct2d"
} else {
    "gdi"
};

/// Times recorded so far.
pub struct Timing {
    origin: Instant,
    /// Milliseconds from the process's creation to `origin`.
    origin_ms: f64,
    phases: Vec<(&'static str, Instant)>,
    /// When the keystroke waiting to be painted arrived.
    pending_key: Option<Instant>,
    keys: Vec<f64>,
}

impl Timing {
    /// Starts timing if the environment variable asks for it.
    pub fn from_env() -> Option<Self> {
        (std::env::var_os(VARIABLE)? == "1").then(Self::start)
    }

    /// Starts timing, reading when the process was created.
    pub fn start() -> Self {
        let origin = Instant::now();
        Timing {
            origin,
            origin_ms: process_age_ms().unwrap_or(0.0),
            phases: Vec::new(),
            pending_key: None,
            keys: Vec::new(),
        }
    }

    /// Records that `name` was reached now.
    pub fn mark(&mut self, name: &'static str) {
        self.phases.push((name, Instant::now()));
    }

    /// The milliseconds from the process's creation to `at`.
    fn ms(&self, at: Instant) -> f64 {
        self.origin_ms + at.duration_since(self.origin).as_secs_f64() * 1000.0
    }

    /// Notes that a keystroke that arrived at `at` changed what is shown, so
    /// the next paint ends its measurement.
    pub fn key(&mut self, at: Instant) {
        self.pending_key.get_or_insert(at);
    }

    /// Notes that a paint has finished, ending the pending keystroke's
    /// measurement if there is one.
    pub fn painted(&mut self) {
        if let Some(at) = self.pending_key.take() {
            self.keys.push(at.elapsed().as_secs_f64() * 1000.0);
        }
    }

    /// The start-up line: the process and renderer, then each phase.
    pub fn startup_line(&self) -> String {
        let mut line = format!("startup pid={} renderer={RENDERER}", process_id());
        for &(name, at) in &self.phases {
            let _ = write!(line, " {name}={:.2}", self.ms(at));
        }
        line
    }

    /// One line per keystroke measured.
    pub fn key_lines(&self) -> Vec<String> {
        self.keys
            .iter()
            .map(|ms| format!("key pid={} renderer={RENDERER} ms={ms:.3}", process_id()))
            .collect()
    }

    /// Appends lines to the log.
    pub fn write(lines: &[String]) {
        if lines.is_empty() {
            return;
        }
        let mut text = lines.join("\n");
        text.push('\n');
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log_path());
        if let Ok(mut file) = file {
            let _ = file.write_all(text.as_bytes());
        }
    }
}

/// Where the log is written.
pub fn log_path() -> PathBuf {
    std::env::temp_dir().join("launcher-timing.log")
}

fn process_id() -> u32 {
    // SAFETY: GetCurrentProcessId has no arguments.
    unsafe { GetCurrentProcessId() }
}

/// The milliseconds from the creation of this process to now.
fn process_age_ms() -> Option<f64> {
    // SAFETY: GetSystemTimePreciseAsFileTime has no arguments.
    let now = unsafe { GetSystemTimePreciseAsFileTime() };
    let mut created = FILETIME::default();
    let mut unused = [FILETIME::default(); 3];
    // SAFETY: the pseudo-handle for the current process is always valid, and
    // every pointer is to a live local.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut unused[0],
            &mut unused[1],
            &mut unused[2],
        )
    }
    .ok()?;
    Some(ticks(now).saturating_sub(ticks(created)) as f64 / 10_000.0)
}

/// A `FILETIME` as one count of 100-nanosecond ticks.
fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_count_from_process_creation() {
        let mut timing = Timing::start();
        assert!(timing.origin_ms > 0.0, "the test process started earlier");
        timing.mark("paint");
        let line = timing.startup_line();
        assert!(line.starts_with("startup pid="), "{line}");
        assert!(line.contains(&format!("renderer={RENDERER}")));
        let paint: f64 = line.rsplit("paint=").next().unwrap().parse().unwrap();
        assert!(paint >= timing.origin_ms - 0.01);
    }

    #[test]
    fn a_keystroke_is_measured_to_the_next_paint() {
        let mut timing = Timing::start();
        timing.painted();
        assert!(timing.key_lines().is_empty(), "a paint with no keystroke");
        let first = Instant::now();
        timing.key(first);
        timing.key(Instant::now());
        timing.painted();
        timing.painted();
        let lines = timing.key_lines();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains(" ms="));
    }

    #[test]
    fn ticks_join_the_halves() {
        let time = FILETIME {
            dwLowDateTime: 5,
            dwHighDateTime: 1,
        };
        assert_eq!(ticks(time), (1 << 32) + 5);
        assert!(log_path().ends_with("launcher-timing.log"));
        Timing::write(&[]);
    }
}
