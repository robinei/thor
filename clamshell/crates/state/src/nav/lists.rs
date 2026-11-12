//! The scrolled lists: the Library's games on the main screen, and on the second screen the Wi-Fi networks,
//! the Bluetooth devices, the apps playing and the backlights, among others. Each keeps its own scroll
//! position ([`Scroll`]), and the Library keeps one per collection.
//!
//! When the pad's focus moves to a row, the list scrolls just enough to show it. When a list changes
//! under the view, the row at the top of the view stays where it is, so a network vanishing above
//! doesn't move the rows under the finger. The exception is a view at the very top, where new rows show.
//!
//! A list's rows are all targets of one kind ([`Id::Row`]). What a row is, how many there are and what a
//! tap on one does are up to the list's feature ([`crate::kit::list::Rows`], [`crate::State::on_row`]). This
//! module only maps each list to its feature.

use std::sync::Arc;

use crate::id::{AudioId, DockId, Id, LibraryViewId, PowerId};
use crate::keymap::screens::Keymapping;
use crate::kit::list::{EMPTY, ItemKey, RowsOf, Scroll};
use crate::library_view::edit::EditId;
use crate::{Dock, Level, Levels, LibraryView, Panel, Pointer, Prefs, Radios, Session, Sys};

/// A scrolled list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ListId {
    /// The Library's games, from the current collection.
    LibraryView,
    Wifi,
    Bluetooth,
    /// The apps playing, in the volume tab.
    Streams,
    Backlights,
    /// The keymap picker: Default, then the keymaps.
    Keymaps,
    /// The curve picker: Off, then the curves.
    Curves,
    /// The lights' picker: Off, then the sets of lights.
    Lights,
    /// A keymap's layers. To pick one to show, it lists all of them, then New layer. To pick one as a
    /// target, it lists all but Base, then New layer.
    Layers,
    /// The time tab's regions, or a region's zones.
    Time,
    /// The dock's rows of tiles, [`crate::dock::DOCK_COLUMNS`] to a row.
    Dock,
    /// A settings tile's menu: its values, then Reset when there is something to reset.
    Values,
    /// The settings grid's rows of tiles, [`crate::GRID_COLUMNS`] to a row (see [`crate::Panel::grid`]).
    Settings,
    /// The Library's edit mode's list: the open folder's rows, or the sources' or runners' (see
    /// [`crate::library_view::edit`]).
    LibraryEdit,
    /// The options of the edit mode's form's chosen field.
    EditChoices,
    /// Help's lines (see [`crate::help`]).
    Help,
}

/// Which part of a row a target is: the row itself, or one of its controls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowPart {
    Main,
    /// The row's level track, for the apps playing and the backlights.
    Level,
    /// The row's mute button, for the apps playing.
    Mute,
    /// The row's Edit button, for the keymaps.
    Edit,
}

impl ListId {
    pub const COUNT: usize = 16;
    pub const ALL: [ListId; ListId::COUNT] = [
        ListId::LibraryView,
        ListId::Wifi,
        ListId::Bluetooth,
        ListId::Streams,
        ListId::Backlights,
        ListId::Keymaps,
        ListId::Curves,
        ListId::Lights,
        ListId::Layers,
        ListId::Time,
        ListId::Dock,
        ListId::Values,
        ListId::Settings,
        ListId::LibraryEdit,
        ListId::EditChoices,
        ListId::Help,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// Row `i`'s main target.
    pub fn row(self, i: u16) -> Id {
        Id::Row { list: self, i, part: RowPart::Main }
    }

    /// Whether the list rests on whole rows. The Library does: a drag or fling ends by settling on a row.
    pub fn whole_rows(self) -> bool {
        self == ListId::LibraryView
    }
}

/// The scroll position of every list but the Library, which keeps one per collection.
#[derive(Debug, Clone, Default)]
pub(crate) struct Scrolls {
    scrolls: [Scroll; ListId::COUNT],
}

impl Scrolls {
    pub(crate) fn get(&self, list: ListId) -> &Scroll {
        // The array has an entry for every list.
        self.scrolls.get(list.index()).unwrap_or(&EMPTY)
    }

    pub(crate) fn get_mut(&mut self, list: ListId) -> Option<&mut Scroll> {
        self.scrolls.get_mut(list.index())
    }
}

/// The lists as they are now: each one's rows, from its feature, and where it is scrolled. Built by
/// [`crate::State::lists`] from the areas.
#[derive(Clone)]
pub struct Lists<'a> {
    pub(crate) scrolls: &'a Scrolls,
    pub(crate) library_view: &'a LibraryView,
    pub(crate) session: &'a Session,
    pub(crate) prefs: &'a Prefs,
    pub(crate) keymapping: &'a Keymapping,
    pub(crate) curving: &'a crate::curve::screens::Curving,
    pub(crate) lighting: &'a crate::lights::screens::Lighting,
    /// How many players there are, as the last one: the settings have a keymap tile for each.
    pub(crate) players: crate::device_view::controllers::Player,
    pub(crate) radios: &'a Radios,
    pub(crate) levels: &'a Levels,
    pub(crate) sys: &'a Sys,
    pub(crate) dock: &'a Dock,
    pub(crate) pointer: &'a Pointer,
    /// The entry the settings panel edits (see [`crate::State::subject`]).
    pub(crate) subject: Option<Arc<str>>,
    /// The open tile menu's rows (see [`crate::State::menu_row`]).
    pub(crate) menu_rows: usize,
}

impl<'a> Lists<'a> {
    fn panel(&self) -> Panel<'a> {
        Panel::new(
            self.subject.clone(),
            self.session,
            self.library_view,
            self.prefs,
            crate::settings::panel::Kinds { keymapping: self.keymapping, curving: self.curving, lighting: self.lighting },
            self.players,
        )
    }

    /// Where `list` is scrolled. For the Library, this is the current collection's position.
    pub fn scroll(&self, list: ListId) -> &'a Scroll {
        match list {
            ListId::LibraryView => self.library_view.scroll(),
            _ => self.scrolls.get(list),
        }
    }

    /// How many rows `list` has now.
    pub fn len(&self, list: ListId) -> usize {
        self.rows(list).len()
    }

    /// A list's rows, from its feature.
    pub(crate) fn rows(&self, list: ListId) -> RowsOf<'a> {
        match list {
            ListId::LibraryView => RowsOf::Of(self.library_view),
            ListId::Wifi => RowsOf::Of(self.radios.wifi()),
            ListId::Bluetooth => RowsOf::Of(self.radios.bluetooth()),
            ListId::Streams => RowsOf::Of(self.levels.audio()),
            ListId::Backlights => RowsOf::Of(self.levels.backlight_rows()),
            ListId::Keymaps => RowsOf::Count(self.panel().picker_rows_len(crate::profiles::picker::Kind::Keymap)),
            ListId::Curves => RowsOf::Count(self.panel().picker_rows_len(crate::profiles::picker::Kind::Curve)),
            ListId::Lights => RowsOf::Count(self.panel().picker_rows_len(crate::profiles::picker::Kind::Lights)),
            ListId::Layers => RowsOf::Count(self.keymapping.layer_rows()),
            ListId::Time => RowsOf::Count(self.sys.time_rows()),
            ListId::Dock => RowsOf::Count(self.dock.items().len().div_ceil(crate::dock::DOCK_COLUMNS)),
            ListId::Values => RowsOf::Count(self.menu_rows),
            ListId::Settings => RowsOf::Count(self.panel().grid().count().div_ceil(crate::GRID_COLUMNS)),
            ListId::LibraryEdit => RowsOf::Count(self.library_view.edit_rows()),
            ListId::EditChoices => RowsOf::Count(self.library_view.edit_choices()),
            ListId::Help => RowsOf::Count(crate::help::rows()),
        }
    }

    /// The list and row a target is in, if it belongs to a row. For a tile of the dock or the settings
    /// grid, this is its row of tiles.
    pub fn of(&self, id: &Id) -> Option<(ListId, usize)> {
        match id {
            Id::Row { list, i, .. } => Some((*list, usize::from(*i))),
            Id::LibraryView(LibraryViewId::Edit(EditId::Row(i))) => Some((ListId::LibraryEdit, usize::from(*i))),
            Id::LibraryView(LibraryViewId::Edit(EditId::Choice(i))) => Some((ListId::EditChoices, usize::from(*i))),
            Id::Dock(DockId::Entry(i)) => Some((ListId::Dock, usize::from(*i) / crate::dock::DOCK_COLUMNS)),
            Id::Settings(tile) => self.panel().grid().position(|t| t == *tile).map(|i| (ListId::Settings, i / crate::GRID_COLUMNS)),
            _ => None,
        }
    }

    /// The same part as the row target `id`, but in row `i`, for moving up or down. A tile moves to the
    /// same column, or to the row's last tile.
    pub fn sibling(&self, id: &Id, i: usize) -> Option<Id> {
        // The tile in the same column of row `i` of a grid of `len` tiles, `columns` to a row.
        let tile = |at: usize, columns: usize, len: usize| (i * columns + at % columns).min(len.checked_sub(1)?).into();
        match id {
            Id::Row { list, part, .. } => Some(Id::Row { list: *list, i: u16::try_from(i).ok()?, part: *part }),
            Id::LibraryView(LibraryViewId::Edit(EditId::Row(_))) => Some(Id::LibraryView(LibraryViewId::Edit(EditId::Row(u16::try_from(i).ok()?)))),
            Id::LibraryView(LibraryViewId::Edit(EditId::Choice(_))) => Some(Id::LibraryView(LibraryViewId::Edit(EditId::Choice(u16::try_from(i).ok()?)))),
            Id::Dock(DockId::Entry(at)) => {
                let tile: Option<usize> = tile(usize::from(*at), crate::dock::DOCK_COLUMNS, self.dock.items().len());
                Some(Id::Dock(DockId::Entry(u16::try_from(tile?).ok()?)))
            }
            Id::Settings(at) => {
                let grid = self.panel().grid();
                let tile: Option<usize> = tile(grid.clone().position(|t| t == *at)?, crate::GRID_COLUMNS, grid.clone().count());
                grid.clone().nth(tile?).map(Id::Settings)
            }
            _ => None,
        }
    }

    /// The key of the item `id` points at now, if `id` is a list item. The UI records it with the target
    /// it draws for `id`.
    pub fn item_key(&self, id: &Id) -> Option<ItemKey> {
        let at = |i: &u16| usize::from(*i);
        match id {
            Id::Row { list, i, .. } => self.rows(*list).key(at(i)),
            Id::Dock(DockId::Entry(i)) => self.dock.items().get(at(i)).map(|e| ItemKey::name(&e.id)),
            Id::LibraryView(LibraryViewId::Collection(i)) => self.library_view.library().collections.get(at(i)).map(|c| ItemKey::name(&c.name)),
            Id::Audio(AudioId::Output(i)) => self.levels.audio().outputs.get(at(i)).map(|o| ItemKey::Number(o.id)),
            Id::Power(PowerId::Spender(i)) => self.sys.battery().spenders.get(at(i)).map(|p| ItemKey::of(&p.group)),
            _ => None,
        }
    }

    /// Where the item with `key` is now, as an id of the same kind as `id`.
    fn find_item(&self, id: &Id, key: &ItemKey) -> Option<Id> {
        let index = |p: Option<usize>| p.and_then(|p| u16::try_from(p).ok());
        match (id, key) {
            (Id::Row { list, part, .. }, key) => index(self.rows(*list).find(key)).map(|i| Id::Row { list: *list, i, part: *part }),
            (Id::Dock(DockId::Entry(_)), ItemKey::Name(_)) => {
                index(self.dock.items().iter().position(|e| ItemKey::name(&e.id) == *key)).map(|i| Id::Dock(DockId::Entry(i)))
            }
            (Id::LibraryView(LibraryViewId::Collection(_)), ItemKey::Name(_)) => {
                index(self.library_view.library().collections.iter().position(|x| ItemKey::name(&x.name) == *key))
                    .map(|i| Id::LibraryView(LibraryViewId::Collection(i)))
            }
            (Id::Power(PowerId::Spender(_)), ItemKey::Name(_)) => {
                index(self.sys.battery().spenders.iter().position(|p| ItemKey::of(&p.group) == *key)).map(|i| Id::Power(PowerId::Spender(i)))
            }
            (Id::Audio(AudioId::Output(_)), ItemKey::Number(n)) => {
                index(self.levels.audio().outputs.iter().position(|x| x.id == *n)).map(|i| Id::Audio(AudioId::Output(i)))
            }
            _ => None,
        }
    }

    /// `id` resolved to the item the press landed on: the same item where it is now, or `None` once it
    /// is gone. Ids that aren't list items, or weren't pressed, are returned as they are.
    pub(crate) fn resolve(&self, id: &Id) -> Option<Id> {
        match self.pointer.pressed_item(id) {
            Some(item) => self.find_item(id, item),
            None => Some(id.clone()),
        }
    }

    /// The target pressed, resolved to where the item the press came down on is now (see
    /// [`Lists::resolve`]), so that the item lit is the one a tap acts on.
    pub fn pressed(&self) -> Option<Id> {
        self.pointer.pressed().and_then(|id| self.resolve(id))
    }

    /// A level row resolved to the one the finger landed on (see [`Lists::resolve`]).
    pub(crate) fn resolve_level(&self, level: Level) -> Option<Level> {
        self.resolve(&level.id()).as_ref().and_then(Level::of)
    }
}

/// What the UI says about a list.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ListEvent {
    /// A finger, a fling or the wheel moved the list by this many rows. Positive is down the list.
    Scroll(ListId, f32),
    /// The list shows this many rows, from the layout.
    Visible(ListId, f32),
}

impl ListEvent {
    pub fn list(self) -> ListId {
        match self {
            ListEvent::Scroll(list, _) | ListEvent::Visible(list, _) => list,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::radios::wifi::{Network, Wifi};
    use crate::testkit::*;
    use crate::*;

    fn network(ssid: &str) -> Network {
        Network { ssid: ssid.into(), strength: 50, ..Network::default() }
    }

    fn networks(s: &mut State, names: &[&str]) {
        read(s, Reading::Wifi(Wifi { present: true, on: true, networks: names.iter().map(|n| network(n)).collect(), ..Wifi::default() }));
    }

    #[test]
    fn rows_under_the_view_stay_when_the_list_changes() {
        let mut s = state();
        networks(&mut s, &["a", "b", "c", "d", "e", "f", "g", "h"]);
        s.applied(ListEvent::Visible(ListId::Wifi, 3.0).into());
        s.applied(ListEvent::Scroll(ListId::Wifi, 2.5).into());
        // "a" vanishes above the view, and "c" stays at the top, half scrolled past.
        networks(&mut s, &["b", "c", "d", "e", "f", "g", "h"]);
        assert_eq!(s.lists().scroll(ListId::Wifi).offset(), 1.5);
        // With the top one gone too, the offset stays, within the ends.
        networks(&mut s, &["b", "d", "e"]);
        assert_eq!(s.lists().scroll(ListId::Wifi).offset(), 0.0);
        // At the very top, a new network above is shown.
        networks(&mut s, &["b", "d", "e", "f", "g"]);
        networks(&mut s, &["new", "b", "d", "e", "f", "g"]);
        assert_eq!(s.lists().scroll(ListId::Wifi).offset(), 0.0);
    }

    /// The dock changes without a reading, and the list follows at once.
    #[test]
    fn a_list_changed_by_any_event_stays_within_its_ends() {
        let mut s = state();
        let ids: Vec<std::sync::Arc<str>> =
            // Three rows with the Library's tile, which is always there.
            s.library_view().library().entries().iter().take(3 * crate::dock::DOCK_COLUMNS - 1).map(|g| g.id.clone()).collect();
        for id in &ids {
            s.applied(Event::Entry(id.clone(), EntryAct::TogglePin));
        }
        s.applied(ListEvent::Visible(ListId::Dock, 1.0).into());
        s.applied(ListEvent::Scroll(ListId::Dock, 10.0).into());
        assert_eq!(s.lists().scroll(ListId::Dock).offset(), 2.0);
        for id in ids.iter().skip(1) {
            s.applied(Event::Entry(id.clone(), EntryAct::TogglePin));
        }
        assert_eq!(s.lists().len(ListId::Dock), 1);
        assert_eq!(s.lists().scroll(ListId::Dock).offset(), 0.0);
    }

    /// A row pressed stays lit as the list changes under the finger, where the tap would act.
    #[test]
    fn the_pressed_item_is_lit_where_it_is_now() {
        let mut s = state();
        networks(&mut s, &["a", "b", "c"]);
        let row = ListId::Wifi.row(2);
        let item = s.lists().item_key(&row);
        s.applied(PointerEvent::Down(row, item).into());
        networks(&mut s, &["b", "c"]);
        assert_eq!(s.lists().pressed(), Some(ListId::Wifi.row(1)));
        networks(&mut s, &["b"]);
        assert_eq!(s.lists().pressed(), None, "gone");
    }

    #[test]
    fn the_pads_focus_on_a_row_shows_it() {
        let mut s = state();
        networks(&mut s, &["a", "b", "c", "d", "e", "f"]);
        s.applied(ListEvent::Visible(ListId::Wifi, 2.0).into());
        s.applied(PointerEvent::Focus(ListId::Wifi.row(4)).into());
        assert_eq!(s.lists().scroll(ListId::Wifi).offset(), 3.0);
        s.applied(PointerEvent::Focus(ListId::Wifi.row(0)).into());
        assert_eq!(s.lists().scroll(ListId::Wifi).offset(), 0.0);
    }

    #[test]
    fn a_tile_a_row_down_keeps_its_column() {
        let mut s = crate::testkit::state();
        let tile = |i| Id::Dock(DockId::Entry(i));
        assert_eq!(s.lists().of(&tile(6)), Some((ListId::Dock, 1)));
        assert_eq!(s.lists().sibling(&tile(0), 1), None, "an empty dock");
        // The settings grid: Power, then a row down FPS cap's column's tile, Scaling.
        let power = Id::Settings(crate::id::SettingsId::Tile(crate::settings::Setting::Power));
        assert_eq!(s.lists().of(&power), Some((ListId::Settings, 0)));
        let below = s.lists().sibling(&power, 1);
        assert_eq!(below, Some(Id::Settings(crate::id::SettingsId::Tile(crate::settings::Setting::Resolution))));
        // The last row short: its last tile.
        let last = s.lists().len(ListId::Settings) - 1;
        let rumble = Id::Settings(crate::id::SettingsId::Tile(crate::settings::Setting::Rumble));
        assert_eq!(s.lists().sibling(&rumble, last), Some(Id::Settings(crate::id::SettingsId::Tile(crate::settings::Setting::BigCores))));
        s.applied(ListEvent::Visible(ListId::Settings, 4.0).into());
        assert_eq!(s.lists().scroll(ListId::Settings).offset(), 0.0);
    }
}
