//! Help, one of ClamShell's own apps on the main screen: the controls in two columns of lines, scrolled
//! together as one list ([`crate::ListId::Help`]). The left column is the buttons, from the tables the
//! pad's input goes by ([`crate::controls`]) and the power key's rules ([`crate::power_key::SAYS`]); the
//! right is touch on the second screen ([`crate::bottom::touch::TOUCH`]) and what is good to know
//! ([`GOOD_TO_KNOW`]). A text's `\n` starts a line of its own, so the lines are known here and each fits its column (the views' tests check that).
//! B or Close closes it.
//!
//! It is pinned to a new user's dock by the starting `dock.json` (packages/thor-session), and opens once
//! by itself when Setup is done ([`crate::setup::wizard`]).

use std::iter::once;

use crate::controls::{self, Controls, HomeAction};
use crate::nav::pad::PadInput;

/// What a new user wouldn't find by looking: each a name and its text.
pub const GOOD_TO_KNOW: [(&str, &str); 10] = [
    ("Playing", "A on a game in the Library;\nHome comes back to it"),
    ("Menus", "hold A, or press long, on a\ntile for its menu"),
    ("Steam", "in the Library's Apps; its\ngames are in Games, Steam"),
    ("Settings", "the settings tab is for the\nprogram in front"),
    ("Second screen", "dims and goes off when\nuntouched; the times are\non the brightness tab"),
    ("Screens off", "the brightness tab's button\nturns both off; a touch or a\nbutton brings them back"),
    ("Power", "Sleep, Restart, Shut down:\nthe Power tab, or the\nLibrary's Tools"),
    ("Pad mouse", "the mouse in the bar, or a\ngame's Mouse tile"),
    ("Screenshots", "in ~/Pictures/Screenshots"),
    ("Help", "in the Library's Apps"),
];

/// The power key's name in Help.
pub const POWER_BUTTON: &str = "Power button";

/// One line of a column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Line {
    /// A section's heading.
    Heading(&'static str),
    /// A space between sections.
    Gap,
    /// A control, or what is good to know, and a line of its text. A text's later lines have no name.
    Row { name: Name, text: &'static str },
}

/// What a row is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Name {
    /// A text's later line.
    None,
    Text(&'static str),
    /// Home on its own.
    Home,
    /// One of Home's combinations, named "Home + " and its inputs.
    HomeWith(&'static Controls<HomeAction>),
    /// One of the pad's buttons on ClamShell's screens.
    Pad(&'static Controls<PadInput>),
}

/// The left column's lines: the buttons.
pub fn left() -> impl Iterator<Item = Line> {
    once(Line::Heading("Buttons"))
        .chain(lines(Name::Home, controls::HOME))
        .chain(controls::HOME_CHORDS.iter().flat_map(|row| lines(Name::HomeWith(row), row.says)))
        .chain(lines(Name::Text(POWER_BUTTON), crate::power_key::SAYS))
        .chain([Line::Gap, Line::Heading("On ClamShell's screens")])
        .chain(controls::PAD.iter().flat_map(|row| lines(Name::Pad(row), row.says)))
}

/// The right column's lines: touch, and what is good to know.
pub fn right() -> impl Iterator<Item = Line> {
    once(Line::Heading("Touch on the second screen"))
        .chain(crate::bottom::touch::TOUCH.iter().flat_map(|(name, text)| lines(Name::Text(name), text)))
        .chain([Line::Gap, Line::Heading("Good to know")])
        .chain(GOOD_TO_KNOW.iter().flat_map(|(name, text)| lines(Name::Text(name), text)))
}

/// How many lines Help shows, the longer column's.
pub fn rows() -> usize {
    left().count().max(right().count())
}

/// `text`'s lines, the first named `name`.
fn lines(name: Name, text: &'static str) -> impl Iterator<Item = Line> {
    text.split('\n').enumerate().map(move |(i, text)| Line::Row { name: if i == 0 { name } else { Name::None }, text })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::*;
    use crate::{BuiltinApp, EntryAct, Event, Id, Init, Top};

    const HELP: &str = "builtin:help";

    /// Help pinned to the dock, as a new user's starting dock has it (see the system's store tests), shows
    /// dimmed until opened, and is unpinned as any entry is, staying in the Library. Open, it is on the
    /// dock until Close or B closes it, and the Library shows again.
    #[test]
    fn help_is_pinned_and_unpinned_like_any_entry_and_closes() {
        let mut s = started(Init { dock: crate::Dock::pinned(vec!["builtin:library".into(), HELP.into()]), ..init() });
        assert!(s.dock().is_pinned(HELP), "pinned");
        assert!(!crate::builtin_apps::always_pinned(HELP), "it can be unpinned");
        launch_now(&mut s, HELP);
        assert_eq!(s.top(), Top::App { app: BuiltinApp::Help, view: 0 });
        assert!(s.session().runs(HELP));
        tap(&mut s, Id::CloseHelp);
        assert!(on_library(&s), "closed: {:?}", s.top());
        assert!(!s.session().runs(HELP));
        let fx = s.applied(Event::Entry(HELP.into(), EntryAct::TogglePin));
        assert!(fx.iter().any(|e| matches!(e, crate::Effect::Save(crate::Save::Dock(ids)) if ids.iter().all(|id| &**id != HELP))), "{fx:?}");
        assert!(!s.dock().items().iter().any(|i| &*i.id == HELP), "off the dock, not running");
        assert!(s.library_view().library().entry(HELP).is_some(), "still in the Library");
    }

    #[test]
    fn every_control_has_a_line() {
        let named = |want: &dyn Fn(&Name) -> bool| left().filter(|l| matches!(l, Line::Row { name, .. } if want(name))).count();
        assert_eq!(named(&|n| matches!(n, Name::HomeWith(_))), controls::HOME_CHORDS.len());
        assert_eq!(named(&|n| matches!(n, Name::Pad(_))), controls::PAD.len());
        assert_eq!(named(&|n| *n == Name::Home), 1);
        assert_eq!(named(&|n| *n == Name::Text(POWER_BUTTON)), 1, "the power key, among the buttons");
        assert_eq!(rows(), left().count().max(right().count()));
    }
}
