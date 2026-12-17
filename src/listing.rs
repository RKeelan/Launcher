//! Completing a path argument from the file system: splitting the typed text
//! into the directory to list and the name being typed, and listing that
//! directory on a worker thread, so a slow drive, such as a network share,
//! never delays a keystroke.

use std::path::{Component, Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use crate::launch::expand_home;

/// The entries of one directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// The directory as typed, such as `~\Src\`.
    pub directory: String,
    /// The names of its entries, sorted ignoring case. A directory that
    /// can't be read has none.
    pub names: Vec<String>,
}

fn is_separator(c: char) -> bool {
    c == '\\' || c == '/'
}

/// Whether `text` is a drive letter and a colon, such as `C:`.
fn is_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

/// Splits typed text that looks like a path into the directory typed so far
/// and the start of the name after it: `C:\Src\la` into `C:\Src\` and `la`.
/// A drive, such as `C:`, or a lone `~` is a directory with nothing after
/// it. Text that has no separator, and is neither of those, is not a path
/// and gives `None`.
pub fn split(text: &str) -> Option<(&str, &str)> {
    if let Some(at) = text.rfind(is_separator) {
        Some(text.split_at(at + 1))
    } else if text == "~" || is_drive(text) {
        Some((text, ""))
    } else {
        None
    }
}

/// An entry's path as typed: `directory` followed by `name`, with a
/// separator between them if `directory` doesn't end with one.
pub fn join(directory: &str, name: &str) -> String {
    if directory.ends_with(is_separator) {
        format!("{directory}{name}")
    } else {
        format!("{directory}\\{name}")
    }
}

/// Whether two typed paths name the same entry: equal ignoring case and any
/// trailing separators.
pub fn same_path(a: &str, b: &str) -> bool {
    let trim = |s: &str| s.trim_end_matches(is_separator).to_lowercase();
    trim(a) == trim(b)
}

/// The folder a typed directory names: `~` expanded to `home`, and a
/// relative path taken from `home`, the folder the program is started in.
pub fn resolve(directory: &str, home: Option<&str>) -> PathBuf {
    let mut expanded = expand_home(directory, home);
    if !expanded.ends_with(is_separator) {
        expanded.push('\\');
    }
    let path = PathBuf::from(expanded);
    let anchored =
        path.has_root() || matches!(path.components().next(), Some(Component::Prefix(_)));
    match home {
        Some(home) if !anchored => Path::new(home).join(path),
        _ => path,
    }
}

/// The names of the entries in `folder`, sorted ignoring case. A folder that
/// can't be read has none, and names that aren't valid Unicode are left out.
pub fn list(folder: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .collect();
    names.sort_by_cached_key(|name| name.to_lowercase());
    names
}

/// Lists directories on a worker thread, started by the first request.
pub struct Lister {
    home: Option<String>,
    /// Called on the worker thread after each listing, to wake the window.
    notify: Option<Box<dyn Fn() + Send>>,
    worker: Option<(Sender<String>, Receiver<Listing>)>,
    /// The directory last asked for, until its listing is taken.
    pending: Option<String>,
}

impl Lister {
    /// A lister that expands `~` to `home` and calls `notify` from the
    /// worker thread when a listing is ready to take.
    pub fn new(home: Option<String>, notify: impl Fn() + Send + 'static) -> Self {
        Lister {
            home,
            notify: Some(Box::new(notify)),
            worker: None,
            pending: None,
        }
    }

    /// Asks for `directory`, as typed, to be listed, unless it is the one
    /// already asked for. Requests that the worker hasn't started when a
    /// newer one arrives are dropped.
    pub fn request(&mut self, directory: &str) {
        if self.pending.as_deref() == Some(directory) {
            return;
        }
        if self.worker.is_none() {
            let Some(notify) = self.notify.take() else {
                return;
            };
            let (requests, inbox) = mpsc::channel();
            let (outbox, results) = mpsc::channel();
            let home = self.home.clone();
            let spawned = std::thread::Builder::new()
                .name("lister".to_owned())
                .spawn(move || serve(&inbox, &outbox, home.as_deref(), &*notify));
            if spawned.is_err() {
                return;
            }
            self.worker = Some((requests, results));
        }
        let Some((requests, _)) = &self.worker else {
            return;
        };
        if requests.send(directory.to_owned()).is_ok() {
            self.pending = Some(directory.to_owned());
        }
    }

    /// The listings finished since the last call, oldest first.
    pub fn take(&mut self) -> Vec<Listing> {
        let Some((_, results)) = &self.worker else {
            return Vec::new();
        };
        let listings: Vec<Listing> = results.try_iter().collect();
        if listings
            .iter()
            .any(|l| self.pending.as_deref() == Some(&l.directory))
        {
            self.pending = None;
        }
        listings
    }
}

/// The worker thread: lists the newest directory asked for, skipping any
/// asked for before it, until the lister is dropped.
fn serve(
    inbox: &Receiver<String>,
    outbox: &Sender<Listing>,
    home: Option<&str>,
    notify: &dyn Fn(),
) {
    while let Ok(first) = inbox.recv() {
        let directory = inbox.try_iter().last().unwrap_or(first);
        let names = list(&resolve(&directory, home));
        if outbox.send(Listing { directory, names }).is_err() {
            return;
        }
        notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn text_with_a_separator_a_drive_or_a_tilde_is_a_path() {
        assert_eq!(split(r"C:\Src\la"), Some((r"C:\Src\", "la")));
        assert_eq!(split(r"C:\"), Some((r"C:\", "")));
        assert_eq!(split("C:"), Some(("C:", "")));
        assert_eq!(split("~"), Some(("~", "")));
        assert_eq!(split("~/Src/web"), Some(("~/Src/", "web")));
        assert_eq!(split(r"\\nas\backups\D"), Some((r"\\nas\backups\", "D")));
        assert_eq!(split(r"Src\la"), Some((r"Src\", "la")));
        assert_eq!(split("launcher"), None);
        assert_eq!(split("~Src"), None);
        assert_eq!(split("C:foo"), None);
        assert_eq!(split("1:"), None);
        assert_eq!(split(""), None);
    }

    #[test]
    fn entries_are_joined_to_the_directory_as_typed() {
        assert_eq!(join(r"C:\Src\", "launcher"), r"C:\Src\launcher");
        assert_eq!(join("~/", "Src"), "~/Src");
        assert_eq!(join("C:", "Windows"), r"C:\Windows");
        assert_eq!(join("~", "Src"), r"~\Src");
    }

    #[test]
    fn paths_are_compared_ignoring_case_and_trailing_separators() {
        assert!(same_path(r"C:\Src\Launcher", r"c:\src\launcher\"));
        assert!(!same_path(r"C:\Src\Launcher", r"C:\Src\Launch"));
    }

    #[test]
    fn typed_directories_are_resolved_from_the_home_folder() {
        let home = Some(r"C:\Users\A");
        assert_eq!(resolve(r"~\Src\", home), PathBuf::from(r"C:\Users\A\Src\"));
        assert_eq!(resolve("~", home), PathBuf::from(r"C:\Users\A\"));
        assert_eq!(resolve("C:", home), PathBuf::from(r"C:\"));
        assert_eq!(resolve(r"D:\Notes\", home), PathBuf::from(r"D:\Notes\"));
        assert_eq!(resolve(r"\Windows\", home), PathBuf::from(r"\Windows\"));
        assert_eq!(resolve(r"Src\", home), PathBuf::from(r"C:\Users\A\Src\"));
        assert_eq!(resolve(r"Src\", None), PathBuf::from(r"Src\"));
        assert_eq!(
            resolve(r"\\nas\backups\", home),
            PathBuf::from(r"\\nas\backups\")
        );
    }

    /// A new, empty folder in the temporary folder, removed when dropped.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("launcher-listing-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_is_listed_sorted_ignoring_case() {
        let folder = Folder::new("list");
        std::fs::create_dir(folder.0.join("beta")).unwrap();
        std::fs::write(folder.0.join("Alpha.txt"), "").unwrap();
        std::fs::write(folder.0.join("gamma"), "").unwrap();
        assert_eq!(list(&folder.0), ["Alpha.txt", "beta", "gamma"]);
        assert!(list(&folder.0.join("missing")).is_empty());
    }

    #[test]
    fn the_worker_lists_the_newest_directory_asked_for() {
        let folder = Folder::new("worker");
        std::fs::create_dir(folder.0.join("Src")).unwrap();
        std::fs::write(folder.0.join("Src").join("main.rs"), "").unwrap();
        std::fs::write(folder.0.join("notes.txt"), "").unwrap();
        let home = folder.0.to_str().unwrap().to_owned();
        let (woken, wakes) = mpsc::channel();
        let mut lister = Lister::new(Some(home), move || {
            let _ = woken.send(());
        });
        assert!(lister.take().is_empty(), "nothing is asked for yet");

        lister.request(r"~\");
        lister.request(r"~\");
        wakes.recv_timeout(Duration::from_secs(10)).unwrap();
        let listings = lister.take();
        assert_eq!(
            listings,
            [Listing {
                directory: r"~\".to_owned(),
                names: vec!["notes.txt".to_owned(), "Src".to_owned()],
            }],
            "asking twice lists once"
        );

        lister.request(r"Src\");
        wakes.recv_timeout(Duration::from_secs(10)).unwrap();
        let listings = lister.take();
        assert_eq!(listings.last().unwrap().names, ["main.rs"]);
        assert_eq!(lister.pending, None);
    }
}
