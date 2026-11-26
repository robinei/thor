//! What ClamShell keeps, as files in its state dir (~/.local/share/clamshell). They are JSON that a person
//! can read and edit. No file both grows and is rewritten whole:
//!
//! - Each thing the state saves whole (see [`Save`]) has a file of its own. It is replaced by writing a
//!   new file and renaming it over the old one, so a write cut short by a crash or power loss leaves the
//!   last complete one.
//!   - `settings/<screen>.json` holds one settings screen's own settings and environment. The files are
//!     `all.json`, `runner-<key>.json` for a runner's level and `entry-<key>.json` for an entry. The key
//!     is the one the entry's units and art are named by (see `clamshell_library::key_of`), and the
//!     screen's id is inside the file. A screen with nothing set has no file.
//!   - `keymaps/named-<name>.json` holds one shared keymap. A keymap owned by an entry or a runner level
//!     is named like that owner's settings file. With no folder, the initial keymaps are used.
//!   - `curves/named-<name>.json` holds one HDR curve, named the same way as keymaps.
//!   - `lights/named-<name>.json` holds one set of stick lights, named the same way.
//!   - `window-rules.json`, `dock.json`, `autostart.json`, `favourites.json`, `resume.json` (where the Library
//!     and the second screen were), `calibration.json` (the controllers' calibrations, by controller),
//!     `controllers.json` (how many players there are, and every controller seen, by key, with its name and player), `brightness.json`, `clock.json`, and `first-start.json` (whether the first start is over, see
//!     `clamshell_state::setup`).
//! - `plays.jsonl` has one line per play: the entry's id, the start in seconds since the epoch and the
//!   duration in seconds. Lines are appended, and a line cut short is skipped.
//!
//! What was fetched about an entry, and a video's length, are kept in the art cache, in a file per entry
//! beside its images (`crate::library::meta::cache`).
//!
//! ClamShell's own writes go through a thread of their own ([`Writer`]) so the disk doesn't hold up the
//! screens. A file that doesn't make sense when read back is logged and left out.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use clamshell_library::{Plays, key_of};
use clamshell_state::curve::{Curve, Curves};
use clamshell_state::keymap::{Keymap, Keymaps};
use clamshell_state::levels::Brightness;
use clamshell_state::lights::{LightSets, Lights};
use clamshell_state::profiles::{Profile, Profiles};
use clamshell_state::session::below::{WindowRule, WindowRules};
use clamshell_state::settings::{Setting, Settings};
use clamshell_state::{Dock, Resume, Save};
use serde::de::DeserializeOwned;

use crate::os::fs::{read_json, write_json};
use serde::{Deserialize, Serialize};

/// A settings screen's file.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
struct Screen {
    /// The screen's id: an entry's id, or `runner:<name>` for a runner's level. All has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    /// The settings by name. For All, only those that aren't at their default.
    #[serde(default)]
    settings: BTreeMap<String, u16>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    env: String,
}

#[derive(Serialize, Deserialize)]
struct Rule {
    entry: String,
    app_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Serialize, Deserialize)]
struct ResumeFile {
    collection: String,
    tab: String,
    /// Each collection's place: the ids of its open groups, then the id of its selected entry.
    places: Vec<(String, Vec<String>)>,
}

#[derive(Serialize, Deserialize)]
struct BrightnessFile {
    #[serde(default)]
    level: Option<u8>,
    /// Each backlight's share of the level (0-100).
    #[serde(default)]
    shares: BTreeMap<String, u8>,
}

#[derive(Serialize, Deserialize)]
struct ClockFile {
    /// 12 or 24.
    hours: u8,
}

#[derive(Serialize, Deserialize)]
struct FirstStartFile {
    done: bool,
}

#[derive(Serialize, Deserialize)]
struct Play {
    id: String,
    start: u64,
    duration: u64,
}

/// The state dir's files.
pub struct Store {
    dir: PathBuf,
    /// The settings screens' files as last written, by name, so only those that changed are written.
    screens: Option<HashMap<String, Screen>>,
    /// The keymaps' files as last written, for the same reason.
    keymaps: Option<HashMap<String, Keymap>>,
    /// The curves' files as last written.
    curves: Option<HashMap<String, Profile<Curve>>>,
    /// The sets of lights' files as last written.
    lights: Option<HashMap<String, Profile<Lights>>>,
}

impl Store {
    pub fn open(dir: &Path) -> Store {
        Store { dir: dir.to_path_buf(), screens: None, keymaps: None, curves: None, lights: None }
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Saves something the state keeps, replacing what was saved before.
    pub fn save(&mut self, save: &Save) -> io::Result<()> {
        let ids = |ids: &[Arc<str>]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        match save {
            Save::Settings(s) => self.save_settings(s),
            Save::Keymaps(k) => self.save_keymaps(k),
            Save::Curves(c) => save_profiles(&self.file("curves"), &mut self.curves, c),
            Save::Lights(l) => save_profiles(&self.file("lights"), &mut self.lights, l),
            Save::Favourites(list) => write_json(&self.file("favourites.json"), list),
            Save::Resume(r) => {
                write_json(&self.file("resume.json"), &ResumeFile { collection: r.collection.clone(), tab: r.tab.clone(), places: r.places.clone() })
            }
            Save::Brightness(b) => write_json(
                &self.file("brightness.json"),
                &BrightnessFile { level: b.level, shares: b.shares.iter().map(|s| (s.backlight.clone(), s.share)).collect() },
            ),
            Save::TwelveHour(on) => write_json(&self.file("clock.json"), &ClockFile { hours: if *on { 12 } else { 24 } }),
            Save::WindowRules(r) => {
                let rules: Vec<Rule> = r.list().iter().map(|r| Rule { entry: r.owner.to_string(), app_id: r.app_id.clone(), title: r.title.clone() }).collect();
                write_json(&self.file("window-rules.json"), &rules)
            }
            Save::Dock(list) => write_json(&self.file("dock.json"), &ids(list)),
            Save::Autostart(list) => write_json(&self.file("autostart.json"), &ids(list)),
            Save::FirstStartDone => write_json(&self.file("first-start.json"), &FirstStartFile { done: true }),
            Save::Calibrations(c) => write_json(&self.file("calibration.json"), c),
            Save::Controllers(c) => write_json(&self.file("controllers.json"), c),
        }
    }

    /// Every entry's plays, summed up.
    pub(crate) fn plays(&self) -> HashMap<String, Plays> {
        let mut out: HashMap<String, Plays> = HashMap::new();
        let path = self.file("plays.jsonl");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => {
                crate::os::log_unread("", &path, &e);
                return out;
            }
        };
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            match serde_json::from_str::<Play>(line) {
                Ok(p) => out.entry(p.id).or_default().add(p.start, p.duration),
                Err(e) => log::warn!("plays.jsonl: {e}: {line}"),
            }
        }
        out
    }

    /// Adds a play of `id`. The line is appended whole in one write and flushed to the disk. After a line
    /// cut short (a crash mid-write), it starts on a line of its own, so only the cut one is lost.
    fn add_play(&self, id: &str, start: u64, duration: u64) -> io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let path = self.file("plays.jsonl");
        let mut line = if ends_mid_line(&path) { String::from("\n") } else { String::new() };
        line.push_str(&serde_json::to_string(&Play { id: id.to_owned(), start, duration }).map_err(io::Error::other)?);
        line.push('\n');
        let mut file = fs::OpenOptions::new().create(true).append(true).open(path)?;
        file.write_all(line.as_bytes())?;
        file.sync_data()
    }

    pub(crate) fn favourites(&self) -> HashSet<String> {
        read_json::<Vec<String>>(&self.file("favourites.json")).unwrap_or_default().into_iter().collect()
    }

    /// The settings and environment. Unknown settings, and values a setting doesn't take, are skipped.
    pub fn settings(&mut self) -> Settings {
        let mut s = Settings::default();
        for screen in self.screens_on_disk().values() {
            let id: Option<Arc<str>> = screen.id.as_deref().map(Arc::from);
            for (name, &value) in &screen.settings {
                match Setting::from_name(name) {
                    Some(setting) if setting.accepts(value) => s.set(id.as_ref(), setting, Some(value)),
                    _ => log::warn!("settings: {name} = {value} isn't a setting it takes: skipped"),
                }
            }
            if !screen.env.is_empty() {
                s.set_env(id, &screen.env);
            }
        }
        s
    }

    /// Reads all settings afresh, failing if an existing folder or JSON file cannot be read.
    /// Missing settings are normal on a first launch. Used by the one-shot Steam launch hook, which
    /// must report failure rather than silently starting a game with defaults.
    pub fn try_settings(&mut self) -> io::Result<Settings> {
        let dir = self.file("settings");
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.screens = Some(HashMap::new());
                return Ok(self.settings());
            }
            Err(e) => return Err(io::Error::new(e.kind(), format!("{}: {e}", dir.display()))),
        };
        let mut screens = HashMap::new();
        for entry in entries {
            let entry = entry.map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", dir.display())))?;
            let path = entry.path();
            if path.extension().is_none_or(|extension| extension != "json") {
                continue;
            }
            let name =
                entry.file_name().into_string().map_err(|_| io::Error::new(io::ErrorKind::InvalidData, format!("{}: invalid filename", dir.display())))?;
            let text = fs::read_to_string(&path).map_err(|e| io::Error::new(e.kind(), format!("{}: {e}", path.display())))?;
            let screen: Screen = serde_json::from_str(&text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("{}: {e}", path.display())))?;
            screens.insert(name, screen);
        }
        self.screens = Some(screens);
        Ok(self.settings())
    }

    /// The settings screens' files on disk, by name.
    fn screens_on_disk(&mut self) -> &HashMap<String, Screen> {
        let dir = self.file("settings");
        self.screens.get_or_insert_with(|| read_folder(&dir))
    }

    /// Saves the settings as one file per screen, writing only the files that changed. Files of screens
    /// that no longer have anything set are removed.
    fn save_settings(&mut self, s: &Settings) -> io::Result<()> {
        let mut screens: HashMap<String, Screen> = HashMap::new();
        let global = Screen {
            id: None,
            settings: Setting::ALL.iter().filter(|&&k| s.global.get(k) != k.default_value()).map(|&k| (k.name().to_owned(), s.global.get(k))).collect(),
            env: s.global_env.clone(),
        };
        screens.insert("all.json".into(), global);
        let ids = s.overrides.keys().chain(s.env.keys());
        for id in ids {
            let settings =
                s.overrides.get(id).map(|o| Setting::ALL.iter().filter_map(|&k| Some((k.name().to_owned(), o.get(k)?))).collect()).unwrap_or_default();
            let env = s.env.get(id).cloned().unwrap_or_default();
            screens.insert(screen_file(id), Screen { id: Some(id.to_string()), settings, env });
        }
        screens.retain(|_, screen| !screen.settings.is_empty() || !screen.env.is_empty());
        let before = std::mem::take(self.screens_on_disk_mut());
        if let Err(e) = write_folder(&self.file("settings"), &before, &screens) {
            // What is on disk isn't known now: read again next time.
            self.screens = None;
            return Err(e);
        }
        self.screens = Some(screens);
        Ok(())
    }

    fn screens_on_disk_mut(&mut self) -> &mut HashMap<String, Screen> {
        self.screens_on_disk();
        self.screens.get_or_insert_default()
    }

    /// The keymaps, by id, or none if they were never saved. A keymap that doesn't read back is logged
    /// and skipped.
    pub fn keymaps(&self) -> Option<Keymaps> {
        read_profiles(&self.file("keymaps"))
    }

    /// The HDR curves, by id, or none if they were never saved (see [`Store::keymaps`]).
    pub fn curves(&self) -> Option<Curves> {
        read_profiles(&self.file("curves"))
    }

    /// The sets of stick lights, by id, or none if they were never saved (see [`Store::keymaps`]).
    pub fn lights(&self) -> Option<LightSets> {
        read_profiles(&self.file("lights"))
    }

    /// Saves each keymap as a file, writing only the files that changed. Files of removed keymaps are
    /// deleted.
    fn save_keymaps(&mut self, k: &Keymaps) -> io::Result<()> {
        save_profiles(&self.file("keymaps"), &mut self.keymaps, k)
    }

    pub fn window_rules(&self) -> WindowRules {
        let rules: Vec<Rule> = read_json(&self.file("window-rules.json")).unwrap_or_default();
        WindowRules::from_list(rules.into_iter().map(|r| WindowRule { owner: r.entry.into(), app_id: r.app_id, title: r.title }).collect())
    }

    /// The dock's pinned entries, in order.
    pub fn dock(&self) -> Dock {
        Dock::pinned(read_json::<Vec<String>>(&self.file("dock.json")).unwrap_or_default().into_iter().map(Arc::from).collect())
    }

    /// The entries started with ClamShell.
    pub fn autostart(&self) -> Vec<Arc<str>> {
        read_json::<Vec<String>>(&self.file("autostart.json")).unwrap_or_default().into_iter().map(Arc::from).collect()
    }

    /// Where the Library and the second screen were, or none if that was never saved.
    pub fn resume(&self) -> Option<Resume> {
        let r: ResumeFile = read_json(&self.file("resume.json"))?;
        Some(Resume { collection: r.collection, tab: r.tab, places: r.places })
    }

    /// Whether the first start is over. If not, the Device view opens at the start.
    pub fn first_start_done(&self) -> bool {
        read_json::<FirstStartFile>(&self.file("first-start.json")).is_some_and(|f| f.done)
    }

    /// The sticks' calibrations, by controller.
    pub fn calibrations(&self) -> clamshell_state::device_view::calibration::Calibrations {
        read_json(&self.file("calibration.json")).unwrap_or_default()
    }

    /// How many players there are, and every controller seen with its player.
    pub fn controllers(&self) -> clamshell_state::device_view::controllers::Saved {
        read_json(&self.file("controllers.json")).unwrap_or_default()
    }

    /// Whether clocks show 12 hours. Otherwise, or if never saved, they show 24.
    pub fn twelve_hour(&self) -> bool {
        read_json::<ClockFile>(&self.file("clock.json")).is_some_and(|c| c.hours == 12)
    }

    pub fn brightness(&self) -> Brightness {
        let Some(file) = read_json::<BrightnessFile>(&self.file("brightness.json")) else {
            return Brightness::default();
        };
        let mut b = Brightness { level: file.level.map(|l| l.min(100)), shares: Vec::new() };
        for (backlight, share) in file.shares {
            b.set_share(&backlight, share.min(100));
        }
        b
    }
}

/// The JSON files in a folder that read as `T`, by name.
fn read_folder<T: DeserializeOwned>(dir: &Path) -> HashMap<String, T> {
    let entries = fs::read_dir(dir)
        .inspect_err(|e| {
            crate::os::log_unread("", dir, e);
        })
        .into_iter()
        .flatten();
    let names = entries.filter_map(|e| e.inspect_err(|e| log::warn!("{}: {e}", dir.display())).ok()).filter_map(|e| e.file_name().into_string().ok());
    names.filter(|n| n.ends_with(".json")).filter_map(|n| Some((n.clone(), read_json::<T>(&dir.join(&n))?))).collect()
}

/// Changes a folder's files from `before` to `now`. Files that changed are written and files no longer in
/// `now` are removed.
fn write_folder<T: Serialize + PartialEq>(dir: &Path, before: &HashMap<String, T>, now: &HashMap<String, T>) -> io::Result<()> {
    for (name, value) in now {
        if before.get(name) != Some(value) {
            write_json(&dir.join(name), value)?;
        }
    }
    for name in before.keys().filter(|n| !now.contains_key(*n)) {
        fs::remove_file(dir.join(name))?;
    }
    Ok(())
}

/// Profiles of one kind (keymaps, curves) from their folder, by id, or none if they were never saved. A
/// profile that doesn't read back is logged and skipped.
fn read_profiles<B: DeserializeOwned + Clone + Default + PartialEq>(dir: &Path) -> Option<Profiles<B>> {
    if !dir.is_dir() {
        return None;
    }
    let mut list: Vec<Profile<B>> = read_folder(dir).into_values().collect();
    list.sort_by_key(|p| p.id);
    Some(Profiles::from_list(list))
}

/// Saves each profile as a file in `dir`, writing only the files that changed since `written` (the files
/// as last written, read from the folder the first time). Files of removed profiles are deleted.
fn save_profiles<B: Serialize + DeserializeOwned + Clone + Default + PartialEq>(
    dir: &Path,
    written: &mut Option<HashMap<String, Profile<B>>>,
    profiles: &Profiles<B>,
) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut files = HashMap::new();
    for profile in profiles.list() {
        let name = profile_file(profile);
        if files.insert(name.clone(), profile.clone()).is_some() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("duplicate profile file {name}")));
        }
    }
    let before = written.take().unwrap_or_else(|| read_folder(dir));
    write_folder(dir, &before, &files)?;
    *written = Some(files);
    Ok(())
}

/// A shared profile uses the named namespace; an owned profile uses its owner's settings filename.
/// The namespaces stay disjoint even when a user names a profile after an owner.
fn profile_file<B>(p: &Profile<B>) -> String {
    match &p.owner {
        Some(owner) => screen_file(owner),
        None => format!("named-{}.json", p.name),
    }
}

/// A settings screen's file name: `runner-<key>.json` for a runner's level, else `entry-<key>.json`.
fn screen_file(id: &str) -> String {
    match id.strip_prefix(clamshell_library::ids::RUNNER) {
        Some(runner) => format!("runner-{}.json", key_of(runner)),
        None => format!("entry-{}.json", key_of(id)),
    }
}

/// A write for the [`Writer`].
pub(crate) enum Write {
    Save(Save),
    /// A play of entry `id`.
    Play {
        id: Arc<str>,
        start: u64,
        duration: u64,
    },
}

/// Makes the state's writes in order on a thread of their own. When dropped, it finishes the writes
/// already sent. Its thread is joined, which [`crate::os::worker::Worker`] doesn't do, so the last writes
/// are made before the program exits.
pub(crate) struct Writer {
    tx: Option<Sender<Write>>,
    thread: Option<JoinHandle<()>>,
}

impl Writer {
    /// A write that fails is logged, and told to `sink` as [`clamshell_state::Event::NotSaved`].
    pub(crate) fn spawn(mut store: Store, sink: impl crate::Sink) -> io::Result<Writer> {
        let (tx, rx) = mpsc::channel::<Write>();
        let thread = crate::os::worker::start("store", move || {
            crate::os::worker::restarted(clamshell_state::Thread::Store.name(), || {
                for write in &rx {
                    let written = match &write {
                        Write::Save(save) => store.save(save),
                        Write::Play { id, start, duration } => store.add_play(id, *start, *duration),
                    };
                    if let Err(e) = written {
                        let file = file_of(&write);
                        log::warn!("store: {file}: {e}");
                        let _ = sink.send(clamshell_state::Event::NotSaved(file));
                    }
                }
            });
        })?;
        Ok(Writer { tx: Some(tx), thread: Some(thread) })
    }

    pub(crate) fn send(&self, write: Write) {
        if self.tx.as_ref().is_none_or(|tx| tx.send(write).is_err()) {
            log::warn!("store: its thread is gone: not written");
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        drop(self.tx.take());
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            log::warn!("store: its thread panicked");
        }
    }
}

/// The file a write goes to, or its folder, as the user is told it wasn't saved.
fn file_of(write: &Write) -> &'static str {
    match write {
        Write::Play { .. } => "plays.jsonl",
        Write::Save(save) => match save {
            Save::Settings(_) => "settings/",
            Save::Keymaps(_) => "keymaps/",
            Save::Curves(_) => "curves/",
            Save::Lights(_) => "lights/",
            Save::Favourites(_) => "favourites.json",
            Save::Resume(_) => "resume.json",
            Save::Brightness(_) => "brightness.json",
            Save::TwelveHour(_) => "clock.json",
            Save::WindowRules(_) => "window-rules.json",
            Save::Dock(_) => "dock.json",
            Save::Autostart(_) => "autostart.json",
            Save::FirstStartDone => "first-start.json",
            Save::Calibrations(_) => "calibration.json",
            Save::Controllers(_) => "controllers.json",
        },
    }
}

/// Whether `path` ends without a newline: its last line was cut short.
fn ends_mid_line(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(path) else { return false };
    let mut last = [0u8];
    file.seek(SeekFrom::End(-1)).is_ok() && file.read_exact(&mut last).is_ok() && last != [b'\n']
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use clamshell_state::keymap::{Binding, Button, Input, Output, PadOut};
    use clamshell_state::levels::Share;

    /// A new user's dock, from the home's starting files (packages/thor-session), has Help pinned, and
    /// every built-in it pins is one of ClamShell's entries.
    #[test]
    fn a_new_users_dock_pins_help() {
        let home = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../packages/thor-session/root/usr/share/thor/home/.local/share/clamshell");
        let dock = Store::open(&home).dock();
        assert!(dock.is_pinned(clamshell_library::BuiltinApp::Help.id()));
        let builtins: Vec<&std::sync::Arc<str>> = dock.pinned_ids().filter(|id| id.starts_with("builtin:")).collect();
        assert!(builtins.iter().all(|id| clamshell_library::BuiltinApp::of(id).is_some()), "{builtins:?}");
    }

    #[test]
    fn the_writer_writes_in_order_and_finishes_before_it_is_gone() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let (sink, told) = mpsc::channel();
        let writer = Writer::spawn(Store::open(dir), sink).unwrap();
        writer.send(Write::Save(Save::Favourites(vec!["a".into()])));
        writer.send(Write::Save(Save::Favourites(vec!["b".into()])));
        writer.send(Write::Play { id: "snes:Zelda.sfc".into(), start: 100, duration: 30 });
        drop(writer);
        let store = Store::open(dir);
        assert_eq!(store.favourites(), HashSet::from(["b".to_owned()]));
        assert_eq!(store.plays().get("snes:Zelda.sfc"), Some(&Plays { count: 1, seconds: 30, last: 130 }));
        assert!(told.try_recv().is_err(), "nothing failed");
    }

    /// A write that fails is told, with its file, so the user hears of it.
    #[test]
    fn a_write_that_fails_is_told() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        // A folder where the file goes: it can't be replaced by a file.
        fs::create_dir_all(dir.join("favourites.json/x")).unwrap();
        let (sink, told) = mpsc::channel();
        let writer = Writer::spawn(Store::open(dir), sink).unwrap();
        writer.send(Write::Save(Save::Favourites(vec!["a".into()])));
        writer.send(Write::Save(Save::Dock(vec!["b".into()])));
        drop(writer);
        assert_eq!(told.try_iter().collect::<Vec<_>>(), [clamshell_state::Event::NotSaved("favourites.json")]);
    }

    #[test]
    fn everything_reads_back_as_saved() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut store = Store::open(dir);
        assert_eq!(store.resume(), None, "nothing saved yet");
        assert_eq!(store.keymaps(), None);

        store.add_play("snes:Zelda.sfc", 100, 30).unwrap();
        store.add_play("snes:Zelda.sfc", 500, 20).unwrap();
        assert_eq!(store.plays().get("snes:Zelda.sfc"), Some(&Plays { count: 2, seconds: 50, last: 520 }));

        store.save(&Save::Favourites(vec!["a".into(), "b".into()])).unwrap();
        store.save(&Save::Favourites(vec!["b".into()])).unwrap();
        assert_eq!(store.favourites(), HashSet::from(["b".to_owned()]));

        let mut keymaps = Keymaps::initial();
        let zelda: Arc<str> = "snes:Zelda.sfc".into();
        let fps = keymaps.add("FPS").unwrap();
        let own = keymaps.make_own(1, &zelda).unwrap();
        keymaps.get_mut(fps).unwrap().set(Input::Button(Button::A), Some(Binding::to(Output::Pad(PadOut::Button(Button::Y)))));
        store.save(&Save::Keymaps(keymaps.clone())).unwrap();
        let back = store.keymaps().unwrap();
        assert_eq!(back, keymaps);
        assert_eq!(back.own_of(&zelda).map(|k| k.id), Some(own));
        let mut files: Vec<String> = fs::read_dir(dir.join("keymaps")).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        files.sort();
        assert_eq!(files, [format!("entry-{}.json", key_of(&zelda)), "named-FPS.json".into(), "named-Nintendo layout.json".into()]);
        keymaps.rename(fps, "Racing");
        store.save(&Save::Keymaps(keymaps.clone())).unwrap();
        assert!(dir.join("keymaps/named-Racing.json").exists() && !dir.join("keymaps/named-FPS.json").exists(), "renamed: its file too");
        assert_eq!(store.keymaps().unwrap(), keymaps);
        store.save(&Save::Keymaps(Keymaps::default())).unwrap();
        assert_eq!(store.keymaps(), Some(Keymaps::default()), "none left: none, not the initial ones");

        let rules = WindowRules::from_list(vec![
            WindowRule { owner: zelda.clone(), app_id: "emu".into(), title: Some("Bottom".into()) },
            WindowRule { owner: zelda.clone(), app_id: "emu2".into(), title: None },
        ]);
        store.save(&Save::WindowRules(rules.clone())).unwrap();
        assert_eq!(store.window_rules(), rules);

        store.save(&Save::Dock(vec!["b".into(), "a".into()])).unwrap();
        assert!(store.dock().pinned_ids().map(|i| &**i).eq(["b", "a"]));
        store.save(&Save::Autostart(vec!["a".into()])).unwrap();
        assert_eq!(store.autostart(), vec![Arc::from("a")]);

        let resume = Resume { collection: "TV".into(), tab: "dock".into(), places: vec![("TV".into(), vec!["tv:Show".into(), "tv:Show/1.mkv".into()])] };
        store.save(&Save::Resume(resume.clone())).unwrap();
        assert_eq!(store.resume(), Some(resume));

        let brightness = Brightness { level: Some(40), shares: vec![Share { backlight: "bottom".into(), share: 70 }] };
        store.save(&Save::Brightness(brightness.clone())).unwrap();
        assert_eq!(store.brightness(), brightness);

        assert!(!store.twelve_hour());
        store.save(&Save::TwelveHour(true)).unwrap();
        assert!(store.twelve_hour());
    }

    /// A damaged file reads as if it were never saved (and is logged): ClamShell starts with that part at
    /// its default rather than not at all.
    #[test]
    fn damaged_files_read_as_never_saved() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for name in ["window-rules.json", "dock.json", "autostart.json", "resume.json", "first-start.json", "calibration.json", "clock.json", "brightness.json"]
        {
            std::fs::write(dir.join(name), b"{ not json \xff").unwrap();
        }
        let store = Store::open(dir);
        assert!(store.window_rules().list().is_empty());
        assert!(store.autostart().is_empty());
        assert!(store.resume().is_none());
        assert!(!store.first_start_done(), "the Device view opens again");
        assert!(store.calibrations().is_empty());
        assert!(!store.twelve_hour());
        assert_eq!(store.brightness(), Brightness::default());
    }

    /// A play line cut short (a crash mid-write) loses that play alone: the next starts on its own line.
    #[test]
    fn a_play_after_a_line_cut_short_is_kept() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        std::fs::write(dir.join("plays.jsonl"), b"{\"id\":\"a\",\"sta").unwrap();
        let store = Store::open(dir);
        store.add_play("b", 100, 60).unwrap();
        assert_eq!(store.plays().get("b").map(|p| p.count), Some(1));
    }

    #[test]
    fn settings_are_a_file_per_screen_written_where_they_changed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let mut store = Store::open(dir);
        let zelda: Arc<str> = "snes:Zelda.sfc".into();
        let snes: Arc<str> = "runner:SNES".into();
        let mut settings = Settings::default();
        settings.set(None, Setting::FpsCap, Some(60));
        settings.set(Some(&zelda), Setting::Power, Some(2));
        settings.set(Some(&snes), Setting::Keymap, Some(3));
        settings.set_env(None, "A=1");
        settings.set_env(Some(zelda.clone()), "B=2");
        store.save(&Save::Settings(settings.clone())).unwrap();
        let mut names: Vec<String> = fs::read_dir(dir.join("settings")).unwrap().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        names.sort();
        assert_eq!(names, ["all.json".to_owned(), format!("entry-{}.json", key_of(&zelda)), format!("runner-{}.json", key_of("SNES"))]);
        assert_eq!(Store::open(dir).settings(), settings);

        // With Zelda's override and environment cleared, its file is gone and All's file is untouched.
        let all = dir.join("settings/all.json");
        let written = fs::metadata(&all).unwrap().modified().unwrap();
        settings.set(Some(&zelda), Setting::Power, None);
        settings.set_env(Some(zelda.clone()), "");
        store.save(&Save::Settings(settings.clone())).unwrap();
        assert!(!dir.join(format!("settings/entry-{}.json", key_of(&zelda))).exists());
        assert_eq!(fs::metadata(&all).unwrap().modified().unwrap(), written, "unchanged: not written");
        assert_eq!(Store::open(dir).settings(), settings);
    }

    #[test]
    fn settings_with_the_old_entry_key_collision_survive_independently() {
        let tmp = tempfile::tempdir().unwrap();
        let first: Arc<str> = "games:game-427945349/disc1.cue".into();
        let second: Arc<str> = "games:game-487404394/disc1.cue".into();
        let mut settings = Settings::default();
        settings.set(Some(&first), Setting::FpsCap, Some(30));
        settings.set(Some(&second), Setting::FpsCap, Some(60));
        Store::open(tmp.path()).save(&Save::Settings(settings.clone())).unwrap();
        assert_eq!(Store::open(tmp.path()).settings(), settings);
        assert_ne!(screen_file(&first), screen_file(&second));
    }

    #[test]
    fn what_doesnt_read_back_is_skipped() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        fs::create_dir_all(dir.join("settings")).unwrap();
        fs::write(dir.join("settings/all.json"), r#"{"settings": {"fps": 33, "nonsense": 1}}"#).unwrap();
        fs::write(dir.join("settings/entry-x.json"), r#"{"id": "x", "settings": {"power": 2}}"#).unwrap();
        fs::write(dir.join("settings/broken.json"), "{").unwrap();
        fs::write(dir.join("plays.jsonl"), "{\"id\": \"a\", \"start\": 1, \"duration\": 2}\n{\"id\": \"a\", \"sta").unwrap();
        let mut store = Store::open(dir);
        let s = store.settings();
        assert_eq!(s.global.get(Setting::FpsCap), Setting::FpsCap.default_value());
        assert_eq!(s.of_in("x", &[]).get(Setting::Power), 2);
        assert_eq!(store.plays().get("a").map(|p| p.count), Some(1), "a line cut short is skipped");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod profile_identity_tests {
    use super::*;
    fn round_trip<B: Serialize + DeserializeOwned + Clone + Default + PartialEq + std::fmt::Debug>() {
        let dir = tempfile::tempdir().unwrap();
        let mut profiles = Profiles::<B>::default();
        let entry: Arc<str> = "snes:Zelda.sfc".into();
        let runner: Arc<str> = "runner:SNES".into();
        profiles.make_own(0, &entry).unwrap();
        profiles.make_own(0, &runner).unwrap();
        let named = profiles.add(screen_file(&entry).trim_end_matches(".json")).unwrap();
        profiles.add(screen_file(&runner).trim_end_matches(".json")).unwrap();
        let mut written = None;
        save_profiles(dir.path(), &mut written, &profiles).unwrap();
        assert_eq!(read_profiles::<B>(dir.path()), Some(profiles.clone()));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
        profiles.rename(named, screen_file(&runner).trim_end_matches(".json"));
        save_profiles(dir.path(), &mut written, &profiles).unwrap();
        assert_eq!(read_profiles::<B>(dir.path()), Some(profiles));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
    }
    #[test]
    fn named_entry_and_runner_profiles_survive_save_and_rename_for_every_kind() {
        round_trip::<clamshell_state::keymap::Layers>();
        round_trip::<Curve>();
        round_trip::<Lights>();
    }
    #[test]
    fn duplicate_profile_files_fail_before_replacing_saved_data() {
        let dir = tempfile::tempdir().unwrap();
        let mut profiles = Profiles::<Curve>::default();
        profiles.add("one").unwrap();
        let mut written = None;
        save_profiles(dir.path(), &mut written, &profiles).unwrap();
        let duplicate = Profiles::from_list(vec![Profile::with(1, "one", Curve::default()), Profile::with(2, "one", Curve::default())]);
        assert_eq!(save_profiles(dir.path(), &mut written, &duplicate).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(read_profiles::<Curve>(dir.path()), Some(profiles));
        assert!(written.is_some());
    }
}
