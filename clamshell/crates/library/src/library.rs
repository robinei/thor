//! The library: every entry in one arena, the tabs (collections) in the Library that list them, and what is
//! derived from them: Recent, Favourites, a group's Continue and a browsed folder's listing.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::index::Index;
use crate::{BrowseKind, Details, Entry, Meta};

/// A tab in the Library. It is a tab from library.json's sources, Games (which also holds the games from Steam
/// and the desktop files), Apps, Recent or Favourites.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub name: String,
    /// The name of its icon among the UI's icons (`gamepad`, `film`, ...), if it has one.
    pub icon: Option<String>,
    /// Set for Recent and Favourites, which are made from the other tabs and rebuilt when plays or
    /// favourites change.
    pub derived: bool,
    /// Its top-level entries, as indices into [`Library::entries`], in title order. Groups appear as
    /// themselves, not their contents.
    pub entries: Vec<usize>,
    /// What it says while it has no entries, such as where its files go; empty for nothing.
    pub hint: String,
}

impl Collection {
    /// A collection of these entries named `name`, without an icon.
    pub fn new(name: &str, entries: Vec<usize>) -> Collection {
        Collection { name: name.into(), icon: None, derived: false, entries, hint: String::new() }
    }

    /// The same, with the icon named `icon`.
    pub fn with_icon(name: &str, icon: &str, games: Vec<usize>) -> Collection {
        Collection { icon: Some(icon.into()), ..Collection::new(name, games) }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    pub collections: Vec<Collection>,
    /// Every entry, each in its slot. Read through [`Library::entries`] and changed through
    /// [`Library::entries_mut`] or the methods here.
    entries: Vec<Entry>,
    /// Problems found while reading it, such as mistakes in library.json or a source's missing dir, to
    /// show to the user.
    pub problems: Vec<Problem>,
    /// The id prefixes (`<source id>:`) of sources whose dir is missing, such as an SD card that isn't
    /// inserted. Their entries are away, not gone.
    pub away: Vec<String>,
    /// The saved favourites of away sources' entries, kept so that saving the favourites doesn't forget
    /// them while their card is out.
    pub away_favourites: Vec<String>,
    /// Slots in `entries` free for the next listing to use. They were held by entries that left a
    /// listing, and by everything inside those.
    pub free: Vec<usize>,
    /// Runners, by key, that come with one of ClamShell's keymaps, by name (see clamshell-state's
    /// `keymap::preset`). The runner uses that keymap until another is chosen for it.
    pub runner_keymaps: Vec<(Arc<str>, String)>,
    /// The order of the tabs, by name; tabs not named come after, in their existing order. `recent` and
    /// `favourites` are set only if library.json declares those tabs.
    pub order: Vec<String>,
    pub recent: Option<OwnTab>,
    pub favourites: Option<OwnTab>,
    /// library.json as read, which the edit mode changes and has written. None if it didn't parse, so
    /// that it isn't written over; a file that isn't there is an empty one.
    pub config: Option<std::sync::Arc<crate::config::Config>>,
    /// The lookups by id and the rest, kept with `entries`.
    index: Index,
}

/// A problem found reading the library, and where in the Library it is shown. All of them are listed
/// in the Tools tab's Rescan library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub text: String,
    /// The tab it concerns, such as a source's, by name. None: the library as a whole, such as a mistake in
    /// library.json, shown in every tab.
    pub tab: Option<String>,
    /// The folder in `tab` it concerns, by id, such as the folder of a source whose emulator lacks a
    /// BIOS file. It is shown in that folder and in the folders inside it, and in no other part of the tab.
    pub folder: Option<Arc<str>>,
}

impl Problem {
    /// A problem of the library as a whole.
    pub fn new(text: String) -> Problem {
        Problem { text, tab: None, folder: None }
    }

    /// Whether it is shown in tab `tab` with the folders `open` open, outermost first.
    pub fn shown_in<'a>(&self, tab: &str, mut open: impl Iterator<Item = &'a str>) -> bool {
        match (&self.tab, &self.folder) {
            (None, _) => true,
            (Some(t), None) => t == tab,
            (Some(t), Some(folder)) => t == tab && open.any(|id| id == &**folder),
        }
    }
}

/// One of ClamShell's own tabs as declared: its name and icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnTab {
    pub name: String,
    pub icon: Option<String>,
}

impl Library {
    /// A library of `entries`, in the tabs `collections`.
    pub fn new(collections: Vec<Collection>, entries: Vec<Entry>) -> Library {
        let mut library = Library { collections, entries, ..Library::default() };
        library.index.build(&library.entries);
        library.report_rejected_keys();
        library
    }

    /// Every entry, by slot: [`Collection::entries`] and [`Entry::items`] are indices into it.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The entries, to change. This drops the index: until [`Library::reindex`], lookups find nothing
    /// (and debug builds stop).
    pub fn entries_mut(&mut self) -> &mut Vec<Entry> {
        self.index.drop_all();
        &mut self.entries
    }

    /// The index, for the lookups made elsewhere in the crate.
    pub(crate) fn index(&self) -> &Index {
        &self.index
    }

    /// Builds the index again, if [`Library::entries_mut`] dropped it.
    pub fn reindex(&mut self) {
        if self.index.stale() {
            self.index.build(&self.entries);
            self.report_rejected_keys();
        }
    }

    fn report_rejected_keys(&mut self) {
        for id in self.index.rejected() {
            let message = format!("{id}: persistent key conflicts with another entry; entry unavailable");
            if !self.problems.iter().any(|p| p.text == message) {
                self.problems.push(Problem::new(message));
            }
        }
    }

    /// Whether the index is what building it from the entries now gives, for debug assertions.
    pub fn index_is_current(&self) -> bool {
        let mut fresh = Index::default();
        fresh.build(&self.entries);
        fresh == self.index
    }

    /// The first video frame in folder `i`, searching its entries in order and into subfolders.
    pub fn first_frame(&self, i: usize) -> Option<PathBuf> {
        let g = self.entries.get(i)?;
        g.items.iter().find_map(|&item| match self.entries.get(item) {
            Some(e) if e.is_group() => self.first_frame(item),
            Some(e) => e.details.shot.clone().filter(|_| e.mpv_file().is_some()),
            None => None,
        })
    }

    /// An entry by its id.
    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.get(self.position(id)?)
    }

    /// The slot of entry `id`: the first, should two have that id.
    pub fn position(&self, id: &str) -> Option<usize> {
        self.index.id(id)
    }

    /// The entry with key `key` ([`Entry::key`]), the first should two have it.
    pub fn entry_by_key(&self, key: &str) -> Option<&Entry> {
        self.entries.get(self.index.key(&self.entries, key)?)
    }

    /// The entry, neither browsed nor a group, whose file is `file`: the first should two have it.
    pub fn entry_of_file(&self, file: &Path) -> Option<&Entry> {
        self.entries.get(self.index.file(&self.entries, file)?)
    }

    /// The first desktop entry named `name` or with that `StartupWMClass`, ignoring ASCII case.
    pub fn entry_by_desktop(&self, name: &str) -> Option<&Entry> {
        self.entries.get(self.index.desktop(&self.entries, name)?)
    }

    /// The first entry of a desktop file with one of the names `names`, exactly.
    pub fn entry_of_desktop_file(&self, names: &[&str]) -> Option<&Entry> {
        self.entries.get(names.iter().filter_map(|name| self.index.desktop_file(&self.entries, name)).min()?)
    }

    /// The runner with key `key`, if an entry has it.
    pub fn runner(&self, key: &str) -> Option<&crate::Runner> {
        self.index.runner(key)
    }

    /// The runners of its entries, by key.
    pub fn runners(&self) -> &[crate::Runner] {
        self.index.runners()
    }

    /// How many entries a scan with id `scan` takes now: those its ids name, outside its own groups.
    pub fn taken(&self, scan: &str) -> usize {
        self.index.taken(scan)
    }

    /// Whether entry `id` is in it, or its source is away.
    pub fn has(&self, id: &str) -> bool {
        self.position(id).is_some() || self.away.iter().any(|p| id.starts_with(p.as_str()))
    }

    /// Rebuilds Recent (the last entries played, without apps) and Favourites, if they are declared, and
    /// puts the tabs in order. Either tab is left out while it is empty.
    pub fn rebuild_derived(&mut self) {
        self.collections.retain(|c| !c.derived);
        let mut recent: Vec<usize> =
            (0..self.entries.len()).filter(|&i| self.entries.get(i).is_some_and(|g| g.plays.count > 0 && !g.app && g.browsed.is_none())).collect();
        recent.sort_by_key(|&i| std::cmp::Reverse(self.entries.get(i).map_or(0, |g| g.plays.last)));
        recent.truncate(RECENT);
        let mut favourites: Vec<usize> = (0..self.entries.len()).filter(|&i| self.entries.get(i).is_some_and(|g| g.favourite && g.browsed.is_none())).collect();
        favourites.sort_by(|&a, &b| {
            let key = |i: usize| self.entries.get(i).map(|g| (&g.sort_key, &g.title));
            key(a).cmp(&key(b))
        });
        let derived = |tab: &OwnTab, entries: Vec<usize>| Collection { icon: tab.icon.clone(), derived: true, ..Collection::new(&tab.name, entries) };
        for (tab, games) in [(&self.recent, recent), (&self.favourites, favourites)] {
            if let Some(tab) = tab.as_ref().filter(|_| !games.is_empty()) {
                let c = derived(tab, games);
                self.collections.push(c);
            }
        }
        let order = &self.order;
        self.collections.sort_by_key(|c| order.iter().position(|n| *n == c.name).unwrap_or(usize::MAX));
    }

    /// The ids of the favourite entries, for saving: those loaded, and those of away sources.
    pub fn favourite_ids(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().filter(|g| g.favourite).map(|g| &*g.id).chain(self.away_favourites.iter().map(String::as_str))
    }

    /// Applies what was fetched about entry `i`. The cover is used if the entry has no art of its own, and
    /// also for entries inside it without art, except videos, whose frame is their picture. The details
    /// and duration are applied as well.
    pub fn apply_meta(&mut self, i: usize, meta: &Meta) {
        let Some(g) = self.entries.get_mut(i) else {
            return;
        };
        if let Some(cover) = meta.cover.as_ref().filter(|_| g.box_front.is_none()) {
            g.box_front = Some(cover.clone());
            let mut inside = g.items.clone();
            while let Some(j) = inside.pop() {
                if let Some(item) = self.entries.get_mut(j).filter(|item| item.box_front.is_none() && item.mpv_file().is_none()) {
                    item.box_front = Some(cover.clone());
                    inside.extend(item.items.iter().copied());
                }
            }
        }
        if let Some(g) = self.entries.get_mut(i) {
            g.details.merge(&meta.details);
            if meta.duration.is_some() {
                g.playback.duration = meta.duration;
            }
        }
    }

    /// Records where mpv left entry `i`'s video, at `at`. None means at its end.
    pub fn set_position(&mut self, i: usize, position: Option<u32>, at: u64) {
        if let Some(g) = self.entries.get_mut(i) {
            (g.playback.position, g.playback.at) = (position, at);
        }
    }

    /// What a group's Continue plays, among the mpv videos inside it in order, including subfolders.
    ///
    /// This is the video played or watched last (see [`Entry::last_watched`]), or the one after it if it
    /// was watched to the end. If none was played, it is the first video. It is none when the last video
    /// was watched to the end, or the group holds no videos (a folder of games).
    pub fn to_continue(&self, group: usize) -> Option<usize> {
        // Walk in order without allocating, since the Library asks every frame to label its Continue.
        let mut walk = ContinueWalk::default();
        for &i in &self.entries.get(group)?.items {
            self.walk_videos(i, &mut walk, 0);
        }
        match walk.last {
            None => walk.first,
            Some((_, last)) if self.entries.get(last).is_some_and(Entry::watched) => walk.after_last,
            Some((_, last)) => Some(last),
        }
    }

    /// Feeds the videos under entry `i` to `walk`, in order. `depth` is how deep in groups this is.
    fn walk_videos(&self, i: usize, walk: &mut ContinueWalk, depth: u8) {
        let Some(g) = self.entries.get(i) else {
            return;
        };
        if g.is_group() {
            if depth < MAX_DEPTH {
                for &item in &g.items {
                    self.walk_videos(item, walk, depth + 1);
                }
            }
            return;
        }
        if g.mpv_file().is_none() {
            return;
        }
        walk.first.get_or_insert(i);
        if std::mem::take(&mut walk.after_pending) {
            walk.after_last = Some(i);
        }
        // Of videos watched at the same time, the last in order wins.
        let played = g.plays.count > 0 || g.playback.position.is_some();
        if played && walk.last.is_none_or(|(at, _)| g.last_watched() >= at) {
            walk.last = Some((g.last_watched(), i));
            walk.after_last = None;
            walk.after_pending = true;
        }
    }

    /// Sets the listing of browsed folder `folder` (see [`crate::Browsed`]) to `entries`, in order.
    ///
    /// An entry that was there before, by id, keeps its slot in `entries`, its own listing and what was
    /// recorded on it since it was listed (see `keep_recorded`). Entries
    /// that are gone, and everything in them, free their slots for later listings but not for this one's
    /// new entries. That way a slot still held open, such as a removed folder the user is inside, never
    /// becomes another entry's straight away. Entries at the top of the Trash become
    /// [`BrowseKind::Trashed`].
    ///
    /// The index is out of date after it, until [`Library::reindex`], which also reports keys a listing
    /// made collide: several listings are applied with one rebuild.
    pub fn set_listing(&mut self, folder: usize, entries: Vec<Entry>) {
        let Some(f) = self.entries.get(folder) else {
            return;
        };
        let trash = f.browsed.as_ref().is_some_and(|b| b.kind == BrowseKind::Trash);
        let old: HashMap<Arc<str>, usize> = f.items.iter().filter_map(|&i| Some((self.entries.get(i)?.id.clone(), i))).collect();
        if let Some(b) = self.entries.get_mut(folder).and_then(|f| f.browsed.as_mut()) {
            b.listed = true;
        }
        let ids: HashSet<&Arc<str>> = entries.iter().map(|e| &e.id).collect();
        let mut gone: Vec<usize> = old.iter().filter(|(id, _)| !ids.contains(id)).map(|(_, &i)| i).collect();
        let mut freed = Vec::new();
        while let Some(i) = gone.pop() {
            if let Some(g) = self.entries.get_mut(i) {
                gone.append(&mut g.items);
                *g = Entry::new("", "");
            }
            freed.push(i);
        }
        let mut items = Vec::with_capacity(entries.len());
        for mut e in entries {
            e.parent = Some(folder);
            if trash && let Some(b) = e.browsed.as_mut() {
                b.kind = BrowseKind::Trashed;
            }
            let i = match old.get(&e.id).copied() {
                Some(i) => {
                    if let Some(g) = self.entries.get_mut(i) {
                        keep_recorded(&mut e, g);
                        *g = e;
                    }
                    i
                }
                None => match self.free.pop() {
                    Some(i) => {
                        if let Some(g) = self.entries.get_mut(i) {
                            *g = e;
                        }
                        i
                    }
                    None => {
                        self.entries.push(e);
                        self.entries.len() - 1
                    }
                },
            };
            items.push(i);
        }
        if let Some(f) = self.entries.get_mut(folder) {
            f.items = items;
        }
        self.free.append(&mut freed);
        self.index.drop_all();
    }

    /// The files that enqueueing entry `i` adds, in order. For a file, that is the file itself. For a
    /// folder, it is its playlist if it has one (for a browsed folder, an `.m3u` entry in it counts).
    /// Otherwise it is the entries opened by runner `key`, in list order and including subfolders. A
    /// browsed folder that isn't listed yet is enqueued as itself, for the player to read.
    pub fn queue_files(&self, i: usize, key: &str) -> Vec<PathBuf> {
        let Some(g) = self.entries.get(i) else {
            return Vec::new();
        };
        if !g.is_group() {
            return g.file.clone().into_iter().collect();
        }
        let m3u =
            |g: &Entry| g.file.as_ref().filter(|f| f.extension().is_some_and(|e| e.eq_ignore_ascii_case("m3u") || e.eq_ignore_ascii_case("m3u8"))).cloned();
        let playlist = g.playlist.clone().or_else(|| g.items.iter().filter_map(|&e| self.entries.get(e)).find_map(m3u));
        if let Some(playlist) = playlist {
            return vec![playlist];
        }
        if g.browsed.as_ref().is_some_and(|b| !b.listed) {
            return g.file.clone().into_iter().collect();
        }
        let mut files = Vec::new();
        let mut stack: Vec<usize> = g.items.iter().rev().copied().collect();
        while let Some(e) = stack.pop() {
            match self.entries.get(e) {
                Some(e) if e.is_group() => stack.extend(e.items.iter().rev()),
                Some(e) if e.runner.as_ref().is_some_and(|r| &*r.key == key) => files.extend(e.file.clone()),
                _ => {}
            }
        }
        files
    }

    /// Gives the folder of each of `places` with an `icon_of` the icon of the entry it names (see
    /// [`crate::config::Place`]). Appends to `missing` each place, by id, whose entry isn't there or has no
    /// icon image, and keeps its folder's own icon.
    pub fn take_icons(&mut self, places: &[crate::config::Place], missing: &mut Vec<String>) {
        for place in places {
            let Some(of) = place.icon_of.as_deref() else { continue };
            let Some(folder) = self.position(&format!("{}{}", crate::ids::PLACE, place.id)) else { continue };
            match self.entry(of).and_then(|e| e.icon.clone()) {
                Some(icon) => {
                    if let Some(f) = self.entries.get_mut(folder) {
                        f.icon = Some(icon);
                    }
                }
                None => missing.push(place.id.clone()),
            }
        }
    }

    /// The groups entry `i` is in, outermost first.
    pub fn groups_of(&self, i: usize) -> Vec<usize> {
        let mut groups = Vec::new();
        let mut at = self.entries.get(i).and_then(|g| g.parent);
        while let Some(g) = at {
            groups.insert(0, g);
            at = self.entries.get(g).and_then(|g| g.parent);
        }
        groups
    }
}

#[cfg(test)]
impl Library {
    /// The same library, indexed with every hash the same.
    pub(crate) fn colliding(mut self) -> Library {
        self.index.collide = true;
        self.index.build(&self.entries);
        self
    }
}

/// The state of [`Library::to_continue`]'s walk: the first video, the one watched last with its time, and
/// the one after that.
#[derive(Default)]
struct ContinueWalk {
    first: Option<usize>,
    last: Option<(u64, usize)>,
    after_last: Option<usize>,
    after_pending: bool,
}

/// The deepest a walk goes into groups, so it always ends. A series with seasons of episodes is two deep.
const MAX_DEPTH: u8 = 8;

/// Entries in the Recent tab.
const RECENT: usize = 20;

/// What `was`, an entry listed before, has that its listing again (`e`) doesn't: its own listing, its
/// plays, where its video was left, whether it is a favourite, and what was fetched about it. The listing
/// brings only what the folder and the cache say.
fn keep_recorded(e: &mut Entry, was: &mut Entry) {
    e.items = std::mem::take(&mut was.items);
    if let (Some(b), Some(old)) = (e.browsed.as_mut(), was.browsed.as_ref()) {
        b.listed = old.listed;
    }
    e.plays = was.plays;
    e.favourite |= was.favourite;
    (e.playback.position, e.playback.at) = (was.playback.position, was.playback.at);
    if e.box_front.is_none() {
        e.box_front = was.box_front.take();
    }
    let shot = e.details.shot.take().or_else(|| was.details.shot.take());
    if e.details == Details::default() {
        e.details = std::mem::take(&mut was.details);
    }
    e.details.shot = shot;
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::{Browsed, RunnerOf, demo};

    #[test]
    fn a_folder_queues_its_playlist_else_its_files_of_the_runner() {
        let music = RunnerOf::new("music", "Music", true);
        let file = |id: &str, runner: Option<&RunnerOf>| Entry {
            file: Some(format!("/m/{id}").into()),
            runner: runner.cloned(),
            parent: Some(0),
            ..Entry::new(id, id)
        };
        let mut games = vec![
            Entry { items: vec![1, 2, 3], ..Entry::new("album", "Album") },
            file("b.mp3", Some(&music)),
            file("cover.jpg", None),
            Entry { items: vec![4], parent: Some(0), ..Entry::new("cd2", "CD 2") },
            Entry { parent: Some(3), ..file("c.flac", Some(&music)) },
        ];
        let mut library = Library::new(Vec::new(), games.clone());
        assert_eq!(library.queue_files(0, &music.key), [PathBuf::from("/m/b.mp3"), "/m/c.flac".into()], "down into CD 2, no cover");
        assert_eq!(library.queue_files(1, &music.key), [PathBuf::from("/m/b.mp3")]);
        games[0].playlist = Some("/m/album.m3u".into());
        *library.entries_mut() = games;
        assert_eq!(library.queue_files(0, &music.key), [PathBuf::from("/m/album.m3u")], "its playlist instead");
    }

    #[test]
    fn recent_and_favourites_come_first() {
        let mut lib = demo::library();
        lib.collections.retain(|c| c.name == "Games");
        lib.entries[2].plays.add(100, 10);
        lib.entries[4].plays.add(500, 10);
        lib.entries[1].favourite = true;
        lib.rebuild_derived();
        let names: Vec<&str> = lib.collections.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["Recent", "Favourites", "Games"]);
        assert_eq!(lib.collections[0].entries, vec![4, 2], "most recent first");
        assert_eq!(lib.collections[1].entries, vec![1]);
        lib.entries[1].favourite = false;
        lib.rebuild_derived();
        assert_eq!(lib.collections.len(), 2, "an empty Favourites goes");
    }

    #[test]
    fn a_series_is_a_group_of_seasons_of_episodes() {
        let lib = demo::library();
        let tv = lib.collections.iter().find(|c| c.name == "TV").unwrap();
        let series = &lib.entries[tv.entries[0]];
        assert!(series.is_group());
        let season = series.items[0];
        let episode = lib.entries[season].items[2];
        assert_eq!(lib.entries[episode].title, "10. The Edge of Forever");
        assert_eq!(lib.groups_of(episode), vec![tv.entries[0], season]);
        assert!(!lib.entries[episode].is_group());
    }

    #[test]
    fn a_series_cover_reaches_its_seasons_but_not_its_videos() {
        let mut lib = demo::library();
        let tv = lib.collections.iter().find(|c| c.name == "TV").unwrap().entries[0];
        let season = lib.entries[tv].items[0];
        let (first, second) = (lib.entries[season].items[0], lib.entries[season].items[1]);
        lib.entries[second].box_front = Some("own.jpg".into());
        let details = Details { summary: "Space.".into(), year: Some(1980), ..Details::default() };
        let meta = Meta { cover: Some("poster.jpg".into()), details, ..Meta::default() };
        lib.apply_meta(tv, &meta);
        assert_eq!(lib.entries[season].box_front.as_deref(), Some(std::path::Path::new("poster.jpg")), "a season");
        assert_eq!(lib.entries[first].box_front, None, "an episode: its frame is its picture");
        assert_eq!(lib.entries[second].box_front.as_deref(), Some(std::path::Path::new("own.jpg")));
        assert_eq!((lib.entries[tv].details.summary.as_str(), lib.entries[tv].details.year), ("Space.", Some(1980)));
    }

    #[test]
    fn continue_goes_on_from_the_episode_played_last() {
        let mut lib = demo::library();
        let tv = lib.collections.iter().find(|c| c.name == "TV").unwrap().entries[0];
        let s1 = lib.entries[tv].items[0];
        let s2 = lib.entries[tv].items[1];
        let (e1, e2, e10) = (lib.entries[s1].items[0], lib.entries[s1].items[1], lib.entries[s1].items[2]);
        let s2e1 = lib.entries[s2].items[0];
        lib.entries[e2].playback.position = None;
        assert_eq!(lib.to_continue(tv), Some(e1), "none played: the first");
        // The first is watched to the end, so mpv kept no place: the next one.
        lib.entries[e1].plays.add(100, 2700);
        assert_eq!(lib.to_continue(tv), Some(e2));
        // The second is left halfway: the second again.
        lib.entries[e2].plays.add(5000, 600);
        lib.entries[e2].playback.position = Some(1200);
        lib.entries[e2].playback.duration = Some(2700);
        assert_eq!(lib.to_continue(tv), Some(e2));
        // Quit during its credits counts as watched, so the next one, across seasons too.
        lib.entries[e2].playback.position = Some(2600);
        assert_eq!(lib.to_continue(tv), Some(e10));
        lib.entries[e10].plays.add(9000, 2700);
        assert_eq!(lib.to_continue(tv), Some(s2e1));
        assert_eq!(lib.to_continue(s1), None, "the season watched");
        // A place mpv kept outside ClamShell wins over earlier plays.
        lib.entries[e1].playback.position = Some(100);
        lib.entries[e1].playback.at = 20_000;
        assert_eq!(lib.to_continue(tv), Some(e1), "watched last, in mpv");
        let games = lib.collections.iter().find(|c| c.name == "Games").unwrap().entries.clone();
        lib.entries.push(Entry { items: games, ..Entry::new("folder:Games/All", "All") });
        assert_eq!(lib.to_continue(lib.entries.len() - 1), None, "games: no Continue");
    }

    fn browsed(id: &str, folder: bool) -> Entry {
        Entry { browsed: Some(Browsed { folder, ..Browsed::default() }), ..Entry::new(id, id.rsplit('/').next().unwrap()) }
    }

    #[test]
    fn listings_keep_places_and_free_what_went() {
        let mut lib = Library::new(Vec::new(), vec![browsed("browse:Home", true)]);
        assert!(lib.entries[0].is_group(), "a folder opens before it is listed");
        lib.set_listing(0, vec![browsed("browse:Home/a", true), browsed("browse:Home/b.txt", false)]);
        lib.reindex();
        assert!(lib.entries[0].browsed.as_ref().unwrap().listed);
        assert_eq!(lib.entries[0].items, vec![1, 2]);
        assert_eq!(lib.entries[1].parent, Some(0));
        lib.set_listing(1, vec![browsed("browse:Home/a/x", false)]);
        lib.reindex();
        // Listed again: a keeps its slot and its listing. b is gone and its slot is freed, but not for c.
        lib.set_listing(0, vec![browsed("browse:Home/a", true), browsed("browse:Home/c", false)]);
        lib.reindex();
        assert_eq!(lib.entries[0].items, vec![1, 4]);
        assert_eq!(&*lib.entries[4].id, "browse:Home/c");
        assert_eq!(lib.entries[1].items, vec![3], "a's listing kept");
        assert!(lib.entries[1].browsed.as_ref().unwrap().listed);
        assert_eq!(lib.free, vec![2]);
        // a is gone, and x in it. d takes b's slot, not a's.
        lib.set_listing(0, vec![browsed("browse:Home/c", false), browsed("browse:Home/d", true)]);
        lib.reindex();
        assert_eq!(lib.entries[0].items, vec![4, 2]);
        let mut free = lib.free.clone();
        free.sort_unstable();
        assert_eq!(free, vec![1, 3]);
        assert!(!lib.has("browse:Home/a/x"));
        assert!(!lib.entries[1].is_group(), "a's place, held open, is no folder now");
    }

    /// Listed again, an entry keeps what was recorded on it: its plays, where its video was left, and what
    /// was fetched about it.
    #[test]
    fn a_listing_again_keeps_what_was_recorded() {
        let mut lib = Library::new(Vec::new(), vec![browsed("browse:Home", true)]);
        lib.set_listing(0, vec![browsed("browse:Home/film.mkv", false)]);
        let g = &mut lib.entries[1];
        g.plays.add(100, 60);
        g.playback.position = Some(42);
        g.details.summary = "A film".into();
        g.box_front = Some("/covers/film.jpg".into());
        lib.set_listing(0, vec![browsed("browse:Home/film.mkv", false)]);
        let g = &lib.entries[1];
        assert_eq!(g.playback.position, Some(42));
        assert_eq!(g.details.summary, "A film");
        assert_eq!(g.box_front.as_deref(), Some(std::path::Path::new("/covers/film.jpg")));
        assert_eq!(g.plays.count, 1);
    }

    /// A folder takes the icon of the entry its place's `icon_of` names. While that entry isn't there or
    /// has no icon, the folder keeps its own (the glyph `icon` names), and the place is said to be missing it.
    #[test]
    fn a_folder_takes_the_icon_of_the_entry_named() {
        use crate::config::Place;
        let folder = || Entry { items: vec![2], glyph: Some("gamepad".into()), ..Entry::new("place:steam", "Steam") };
        let app = |icon: Option<&str>| Entry { icon: icon.map(PathBuf::from), app: true, ..Entry::new("desktop:steam", "Steam") };
        let game = Entry { parent: Some(0), ..Entry::new("steam:10", "Arma") };
        let places =
            [Place { id: "steam".into(), name: "Steam".into(), icon: Some("gamepad".into()), icon_of: Some("desktop:steam".into()), ..Place::default() }];
        let mut missing = Vec::new();
        let mut lib = Library::new(Vec::new(), vec![folder(), app(Some("/icons/steam.png")), game.clone()]);
        lib.take_icons(&places, &mut missing);
        assert_eq!(lib.entries[0].icon.as_deref(), Some(Path::new("/icons/steam.png")));
        assert!(missing.is_empty());
        for (entries, why) in [(vec![folder(), app(None), game.clone()], "no icon"), (vec![folder(), Entry::new("desktop:foot", "Foot"), game], "not there")] {
            let mut lib = Library::new(Vec::new(), entries);
            lib.take_icons(&places, &mut missing);
            assert_eq!((lib.entries[0].icon.as_deref(), lib.entries[0].glyph.as_deref()), (None, Some("gamepad")), "{why}: its own");
        }
        assert_eq!(missing, ["steam", "steam"]);
    }

    #[test]
    fn the_trashs_top_entries_can_be_restored() {
        let mut trash = browsed("browse:Trash", true);
        trash.browsed.as_mut().unwrap().kind = BrowseKind::Trash;
        let mut lib = Library::new(Vec::new(), vec![trash]);
        lib.set_listing(0, vec![browsed("browse:Trash/old", true)]);
        assert_eq!(lib.entries[1].browsed.as_ref().unwrap().kind, BrowseKind::Trashed);
        lib.set_listing(1, vec![browsed("browse:Trash/old/in", false)]);
        assert_eq!(lib.entries[2].browsed.as_ref().unwrap().kind, BrowseKind::Plain, "only the top");
    }
}
