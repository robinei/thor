//! An entry is a game, an app, a film, a file, or a group of them, such as a series' seasons and episodes
//! or a folder. It holds how the entry launches, what was fetched about it, a video's playback position,
//! and its key and colour.

use std::path::PathBuf;
use std::sync::Arc;

use crate::{Plays, RunnerOf, hash, sort};

/// How an entry starts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Launch {
    /// Nothing to start. This is a group, which opens in the Library.
    #[default]
    None,
    /// Through Steam.
    Steam { appid: u32 },
    /// A program with its arguments, already filled in. It runs in `workdir`, or in the home dir if that
    /// is none.
    Program { argv: Vec<String>, workdir: Option<PathBuf> },
    /// One of ClamShell's own tools (the Tools tab).
    Tool(Tool),
    /// One of ClamShell's own screens on the main screen.
    Builtin(BuiltinApp),
}

/// ClamShell's own apps on the main screen, entries like any other: placed in the library, and on the
/// dock while they run. This is who each is, as an entry; what each does is its definition in
/// clamshell-state (`builtin_apps`), and how it looks its view in clamshell-views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum BuiltinApp {
    /// What the device has, browsed. It always runs.
    #[default]
    Library,
    /// Calibrating the controller and the screen, the password and remote login.
    Device,
    /// The first start's steps. It has no entry: it shows by itself while needed.
    Setup,
    /// ClamShell's controls and what is good to know.
    Help,
}

impl BuiltinApp {
    /// Every one, in declaration order (see [`BuiltinApp::index`]).
    pub const ALL: [BuiltinApp; 4] = [BuiltinApp::Library, BuiltinApp::Device, BuiltinApp::Setup, BuiltinApp::Help];
    /// Those that are library entries.
    pub const ENTRIES: [BuiltinApp; 3] = [BuiltinApp::Library, BuiltinApp::Device, BuiltinApp::Help];

    /// Its name in library.json's `builtin` places.
    pub fn name(self) -> &'static str {
        self.id().strip_prefix("builtin:").unwrap_or_default()
    }

    /// Its entry's id.
    pub fn id(self) -> &'static str {
        match self {
            BuiltinApp::Library => "builtin:library",
            BuiltinApp::Device => "builtin:device",
            BuiltinApp::Setup => "builtin:setup",
            BuiltinApp::Help => "builtin:help",
        }
    }

    /// The built-in whose entry is `id`, if one is.
    pub fn of(id: &str) -> Option<BuiltinApp> {
        BuiltinApp::ENTRIES.into_iter().find(|b| b.id() == id)
    }

    /// Its place in [`BuiltinApp::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }

    /// Its entry's title.
    pub fn title(self) -> &'static str {
        match self {
            BuiltinApp::Library => "Library",
            BuiltinApp::Device => "Device",
            BuiltinApp::Setup => "Setup",
            BuiltinApp::Help => "Help",
        }
    }

    /// What it is for, as its entry's summary.
    pub fn about(self) -> &'static str {
        match self {
            BuiltinApp::Library => "What the device has: games, films, files and apps.",
            BuiltinApp::Device => {
                "Calibrates the controller's sticks and gyro and the top screen's refresh rate; sets the password and remote login; Wi-Fi and the time zone."
            }
            BuiltinApp::Setup => "The first start's steps: the password, Wi-Fi and the time zone.",
            BuiltinApp::Help => "The buttons, their combinations with Home, touch on the second screen, and what is good to know.",
        }
    }
}

/// ClamShell's own tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    /// Reads the library again (library.json, its folders, Steam, the desktop files), then fetches the
    /// missing covers and details.
    Rescan,
    /// Tries again for the entries whose covers and details weren't found, then rescans.
    Refetch,
    /// Sleep, Restart or Shut down, as the Power tab's buttons do them (clamshell-state's `power`).
    Power(PowerAct),
}

/// Sleep, Restart and Shut down: the Power tab's buttons, and the Tools' entries that do the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PowerAct {
    Sleep,
    Restart,
    ShutDown,
}

impl PowerAct {
    pub const ALL: [PowerAct; 3] = [PowerAct::Sleep, PowerAct::Restart, PowerAct::ShutDown];
}

impl Launch {
    /// A program with these arguments, in the home dir.
    pub fn program(argv: Vec<String>) -> Launch {
        Launch::Program { argv, workdir: None }
    }
}

/// One entry as the rest of the program sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// A stable id: `<source id>:<path in the source's dir>`, `steam:<appid>` or `desktop:<file id>`.
    /// Focus, settings and play time are keyed by it. It is shared so the UI can put it in a frame's
    /// targets without allocating.
    pub id: Arc<str>,
    /// The id made fit for unit and slice names (see [`key_of`]). Its launches are named by it.
    pub key: String,
    pub title: String,
    /// What it sorts by (see [`sort`]).
    pub sort_key: Vec<(u8, char)>,
    /// A colour shown instead of box art while there is none or it is loading. It is 0xRRGGBB, derived
    /// from the id.
    pub color: u32,
    pub launch: Launch,
    /// The entry's file or folder in its content dir. Steam games and desktop files have none.
    pub file: Option<PathBuf>,
    pub box_front: Option<PathBuf>,
    /// An icon, such as an app's icon or a folder's small picture. It is drawn where there is no box art;
    /// in a folder's row it is drawn before the name.
    pub icon: Option<PathBuf>,
    /// One of the UI's own icons by name (`folder`, `file`, `gamepad`), drawn where there is no picture.
    /// Browsed entries and folders from library.json's places use it.
    pub glyph: Option<Arc<str>>,
    /// What was fetched about it (see [`crate::Meta`]).
    pub details: Details,
    /// For a video mpv plays: where it was left and how long it is.
    pub playback: Playback,
    /// An app rather than a game or a film. Recent leaves it out.
    pub app: bool,
    /// Whether launching it again while it runs makes sense, for the dock menu's Open another. This is
    /// true for an app from a desktop file, which opens a new window each time, unless its file says it
    /// has one main window (`SingleMainWindow`). It is false for games and opened files.
    pub another: bool,
    /// A group's entries in order, such as a series' seasons or a season's episodes, as indices into
    /// [`crate::Library::entries`]. Empty for anything else.
    pub items: Vec<usize>,
    /// The group it is in, if any.
    pub parent: Option<usize>,
    /// Play history and favourite, as kept by clamshell-system's `store`.
    pub plays: Plays,
    pub favourite: bool,
    /// Set for a file or folder in a browsed dir (see [`Browsed`]).
    pub browsed: Option<Browsed>,
    /// A folder's playlist, an `.m3u` in it. Enqueueing the folder enqueues this instead of its entries.
    pub playlist: Option<PathBuf>,
    /// The runner that opens it, from library.json or ClamShell's own. Scanned entries, folders of them
    /// and browsed files have their runner; apps and games from desktop files have Desktop, and Steam
    /// games have Steam. ClamShell's own tools have none.
    pub runner: Option<RunnerOf>,
    /// For an app or game from a desktop file, its `StartupWMClass`: the app id or X11 class its windows
    /// have, where that isn't the file's name (Heroic's windows are `heroic`, its file
    /// `com.heroicgameslauncher.hgl`).
    pub wm_class: Option<String>,
}

/// What was fetched about an entry (see [`crate::Meta`]): a screenshot or a film's backdrop, a summary,
/// the year it came out and who made it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Details {
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub shot: Option<PathBuf>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "String::is_empty"))]
    pub summary: String,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "Option::is_none"))]
    pub year: Option<u16>,
    #[cfg_attr(feature = "serde", serde(default, skip_serializing_if = "String::is_empty"))]
    pub developer: String,
}

impl Details {
    /// Overwrites each detail that `found` has.
    pub fn merge(&mut self, found: &Details) {
        if found.shot.is_some() {
            self.shot.clone_from(&found.shot);
        }
        if !found.summary.is_empty() {
            self.summary.clone_from(&found.summary);
        }
        if found.year.is_some() {
            self.year = found.year;
        }
        if !found.developer.is_empty() {
            self.developer.clone_from(&found.developer);
        }
    }
}

/// A video's playback state.
///
/// `position` is where mpv was when it last quit, in seconds; it is none if the video wasn't started or
/// was watched to the end. `at` is when mpv saved that position, in seconds since the epoch; that is
/// when it was watched, possibly outside ClamShell. `duration` is the video's length in seconds, once
/// read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Playback {
    pub position: Option<u32>,
    pub at: u64,
    pub duration: Option<u32>,
}

/// A file or folder in a browsed dir, from library.json's `browse` or removable storage. It isn't
/// scanned but listed when its folder is opened; its entries' ids are the folder's id, `/` and their
/// names. It has file actions instead of a game's: no favourite, no pin, and it isn't in Recent.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Browsed {
    /// A folder, which opens, rather than a file.
    pub folder: bool,
    /// A folder whose entries have been listed into its `items`.
    pub listed: bool,
    /// An archive (zip, 7z, rar, tar) browsed as a folder. Its entries are those of its read-only mount.
    pub archive: bool,
    /// A folder whose contents can't be changed because it isn't writable, such as an archive's or a
    /// system folder.
    pub locked: bool,
    /// A file that may be run: one of its executable bits is set.
    pub executable: bool,
    pub kind: BrowseKind,
    /// A file's size in bytes, and when it was last changed in seconds since the epoch (0 if not known).
    pub size: Option<u64>,
    pub modified: u64,
}

/// What a browsed entry is besides a file or folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum BrowseKind {
    #[default]
    Plain,
    /// A dir named by library.json's `browse`.
    Root,
    /// The top of a removable filesystem, with its device for ejecting.
    Removable(String),
    /// The Trash, meaning its `files` dir.
    Trash,
    /// An item at the top of the Trash, which can be restored.
    Trashed,
}

impl Entry {
    pub fn new(id: &str, title: &str) -> Self {
        Entry {
            id: id.into(),
            key: key_of(id),
            title: title.into(),
            sort_key: sort::key(title),
            color: color_of(id),
            launch: Launch::None,
            file: None,
            box_front: None,
            icon: None,
            glyph: None,
            playlist: None,
            details: Details::default(),
            playback: Playback::default(),
            app: false,
            another: false,
            items: Vec::new(),
            parent: None,
            plays: Plays::default(),
            favourite: false,
            browsed: None,
            runner: None,
            wm_class: None,
        }
    }

    /// Whether it is a group, which opens rather than starts: one with entries, or a browsed folder.
    pub fn is_group(&self) -> bool {
        !self.items.is_empty() || self.browsed.as_ref().is_some_and(|b| b.folder)
    }

    /// Whether it has settings of its own, beside its runner's: it isn't one of ClamShell's own screens or
    /// tools, which start no program for settings to apply to, a browsed file (whose name can change at
    /// any time) or a group, and its runner, if any, gives its items their own. Without a runner either,
    /// as ClamShell's screens and tools and a folder of no runner's are, the settings panel offers only All.
    pub fn own_settings(&self) -> bool {
        !matches!(self.launch, Launch::Tool(_) | Launch::Builtin(_))
            && self.browsed.is_none()
            && !self.is_group()
            && self.runner.as_ref().is_none_or(|r| r.item_settings)
    }

    /// Whether it is a game, rather than an app, a game launcher, a film, a file or a group. Games are
    /// paused when hidden by default, as consoles do.
    pub fn is_game(&self) -> bool {
        !self.app && self.browsed.is_none() && self.mpv_file().is_none() && !self.is_group()
    }

    /// For a browsed folder, its dir, which is listed when the folder is opened.
    pub fn browsed_dir(&self) -> Option<&std::path::Path> {
        self.file.as_deref().filter(|_| self.browsed.as_ref().is_some_and(|b| b.folder))
    }

    /// The entry's file, if its launch command runs mpv. mpv keeps its place by this file.
    pub fn mpv_file(&self) -> Option<&std::path::Path> {
        let Launch::Program { argv, .. } = &self.launch else {
            return None;
        };
        let program = argv.first().map(|p| p.rsplit('/').next().unwrap_or(p));
        self.file.as_deref().filter(|_| program == Some("mpv"))
    }

    /// When it was last played or watched, in seconds since the epoch. This is the later of the last play
    /// through ClamShell and the time mpv saved its place.
    pub fn last_watched(&self) -> u64 {
        self.plays.last.max(self.playback.at)
    }

    /// Whether it was watched: played to the end, so mpv keeps no place, or quit near the end (past
    /// [`DONE`]).
    pub fn watched(&self) -> bool {
        match (self.playback.position, self.playback.duration) {
            (None, _) => self.plays.count > 0,
            (Some(at), Some(length)) => length > 0 && f64::from(at) >= f64::from(length) * DONE,
            (Some(_), None) => false,
        }
    }
}

/// How far into a video counts as watched, leaving room for the credits.
pub const DONE: f64 = 0.9;

/// An entry's key, made from its id. Its launches' units and slice and its settings file are named by it.
///
/// It has only letters, digits and `_`, because `-` separates the parts of those names. It is the id's
/// last part (the file name without its extension, or what follows `:`), lowercased and cut to 16
/// characters, so that it reads as what it is, then `_` and 16 hex digits of FNV-1a (64 bits) of the
/// whole id, so that similar ids stay distinct. The library rejects colliding keys before indexing
/// entries, so a collision is reported rather than aliasing another entry.
pub fn key_of(id: &str) -> String {
    let last = id.rsplit(['/', ':']).next().unwrap_or(id);
    let stem = last.rsplit_once('.').map_or(last, |(stem, _)| stem);
    let slug: String = stem.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).take(16).collect();
    let slug = match slug.trim_matches('_') {
        "" => "entry",
        trimmed => trimmed,
    };
    format!("{slug}_{:016x}", hash::fnv1a64(id.as_bytes()))
}

/// Whether a formatted full entry id has `key`, without allocating the id: its hash is compared with the
/// key's hash part. This lets scope recovery verify a window or tray identity before constructing an entry.
pub fn key_matches(id: std::fmt::Arguments<'_>, key: &str) -> bool {
    use std::fmt::Write;
    let Some((_, digits)) = key.rsplit_once('_') else { return false };
    let Ok(wanted) = u64::from_str_radix(digits, 16) else { return false };
    let mut hash = hash::Fnv64::default();
    digits.len() == 16 && hash.write_fmt(id).is_ok() && std::hash::Hasher::finish(&hash) == wanted
}

/// A muted colour from a hash of `id`, stable across runs.
pub(crate) fn color_of(id: &str) -> u32 {
    let h = hash::fnv1a32(id.as_bytes());
    let channel = |shift: u32| 0x40 + ((h >> shift) & 0x7f);
    (channel(16) << 16) | (channel(8) << 8) | channel(0)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    #[test]
    fn colours_are_stable_and_muted() {
        assert_eq!(color_of("steam:1"), color_of("steam:1"));
        let c = color_of("anything");
        for shift in [0, 8, 16] {
            assert!((c >> shift) & 0xff >= 0x40);
        }
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn keys_use_the_complete_id_and_remain_bounded() {
        assert_eq!(key_of("desktop:foot"), format!("foot_{:016x}", hash::fnv1a64(b"desktop:foot")));
        assert!(key_of("games:Zelda - A Link.sfc").starts_with("zelda___a_link_"), "readable, cut to 16");
        assert!(key_of("games:...").starts_with("entry_"));
        let first = key_of("games:game-427945349/disc1.cue");
        let second = key_of("games:game-487404394/disc1.cue");
        assert_ne!(first, second, "these ids collided under the old 24-bit hash");
        assert!(key_of(&"x".repeat(4096)).len() <= 16 + 1 + 16);
    }
}

#[cfg(test)]
mod key_match_tests {
    use super::*;

    #[test]
    fn formatted_identity_matches_only_its_complete_key() {
        for id in ["window:steam_app_620", "window:12345", "tray:thing", "window:あいう"] {
            assert!(key_matches(format_args!("{id}"), &key_of(id)));
            assert!(!key_matches(format_args!("{id}!"), &key_of(id)));
            assert!(!key_matches(format_args!("{id}"), "short"));
        }
        assert!(key_matches(format_args!("{}{}", "window:", 12345), &key_of("window:12345")));
    }
}
