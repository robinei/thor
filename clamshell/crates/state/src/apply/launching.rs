//! Launching entries: played, shown, opened again, enqueued, and what is done to an entry by the dock or
//! the Library.

use std::sync::Arc;

use crate::out::Out;
use crate::session::running::{Instead, LaunchRequest, Launched, Start};
use crate::session::windows::WindowCommand;
use crate::{Effect, EntryAct, Launch, LaunchEvent, Save, State};
use clamshell_library::BuiltinApp;

impl State {
    /// Something done to entry `id`.
    pub(crate) fn on_entry(&mut self, id: Arc<str>, act: EntryAct, out: &mut Out) {
        match act {
            EntryAct::Play => self.play(id, out),
            // A built-in is shown as it is started.
            EntryAct::Show if BuiltinApp::of(&id).is_some() => self.play(id, out),
            EntryAct::Show => self.show(&id, out),
            EntryAct::OpenAnother => self.open_another(id, out),
            EntryAct::Suspend => self.session.suspend(&id, self.clock.mono(), out),
            EntryAct::ToggleAutostart => self.session.toggle_autostart(id, out),
            EntryAct::TogglePin => self.dock.toggle_pin(id, &self.session, out),
            // A built-in isn't a process: Quit closes one that runs while open; one that always runs stays.
            EntryAct::Quit | EntryAct::ForceKill if let Some(app) = BuiltinApp::of(&id) => {
                if crate::builtin_apps::definition(app).runs == crate::builtin_apps::Runs::WhileOpen {
                    self.session.close_app(app);
                }
            }
            EntryAct::Quit => self.session.quit(&id, self.clock.mono(), self.library_view.library(), out),
            EntryAct::ForceKill => self.session.force_kill(&id, self.clock.mono(), self.library_view.library(), out),
        }
    }

    pub(crate) fn on_launch_event(&mut self, event: LaunchEvent, out: &mut Out) {
        match event {
            LaunchEvent::Position { entry, position } => self.library_view.set_position(&entry, position, self.clock.unix()),
            // A launch that never started doesn't change what runs, but it is no longer starting.
            LaunchEvent::LaunchFailed { entry, unit } => {
                self.session.launch_failed(entry, &unit, self.library_view.library(), &self.clock, self.bottom.notice_mut(), out)
            }
        }
    }

    /// The Library's action on its selected entry, or a tap on a stopped dock entry: shows the entry if it runs,
    /// or else starts it. A group isn't started; it is shown open in the Library.
    fn play(&mut self, entry: Arc<str>, out: &mut Out) {
        // A browsed file that is also a library entry plays as that entry.
        let entry = self.library_view.entry_of_file(&entry).unwrap_or(entry);
        if self.session.running(&entry).is_some() {
            self.show(&entry, out);
            return;
        }
        self.launch_asked(entry, None, out);
    }

    /// Launches `entry` in front, as the user asked for it (Play, the dock, Open another, Enqueue), with
    /// the Starting notice at once if it was launched. The notice lasts a moment; the dock tile and the
    /// Library's details say it is starting until its window comes (see [`State::starting`]).
    fn launch_asked(&mut self, entry: Arc<str>, command: Option<Launch>, out: &mut Out) {
        let title = self.library_view.entry(&entry).map(|g| g.title.clone());
        if self.launch(entry, command, Start::Front, out) == Launched::Yes
            && let Some(title) = title
        {
            self.bottom.notice_mut().show(crate::bottom::notice::NoticeKind::Starting(title), self.clock.mono());
        }
    }

    /// Shows running entry `id` (see [`crate::Session::show`]), on the bottom screen if all its windows are there.
    fn show(&mut self, id: &str, out: &mut Out) {
        let below = self.session.windows_of(id).any(|w| self.session.below(w.id));
        if self.session.show(id, &self.clock, self.library_view.library(), self.bottom.notice_mut(), out)
            || (below && !self.bottom.shows_windows(&self.session))
        {
            self.bottom.show_below();
        }
    }

    /// Shows built-in `b` on the main screen. The focus starts where its view says (see
    /// [`crate::Top::App`]).
    pub(crate) fn show_app(&mut self, b: BuiltinApp) {
        self.session.cancel_front_launch();
        self.session.command(WindowCommand::Show(b));
    }

    /// Puts the app needed now, if one is, in front, over any window, and closes one that runs and is no
    /// longer needed (see [`crate::builtin_apps::BuiltinAppDefinition::needed`]).
    pub(crate) fn follow_needed(&mut self) {
        let needed = crate::builtin_apps::needed(self);
        for app in BuiltinApp::ALL {
            let shows_by_need = crate::builtin_apps::definition(app).needed.is_some();
            if shows_by_need && needed != Some(app) && self.session.runs_app(app) {
                self.session.close_app(app);
            }
        }
        if let Some(app) = needed
            && self.session.shown_app() != Some(app)
        {
            self.show_app(app);
        }
    }

    /// The dock menu's Open another: launches `id` again, if that is offered (see [`State::opens_another`]).
    fn open_another(&mut self, id: Arc<str>, out: &mut Out) {
        if self.opens_another(&id) {
            self.launch_asked(id, None, out);
        }
    }

    /// Launches `entry` (see [`crate::Session::launch`]), or does what the session says instead: a built-in
    /// app shown, a group shown open in the Library, or a running entry shown. As a launch starts, where the Library
    /// and the second screen are is saved.
    pub(crate) fn launch(&mut self, entry: Arc<str>, command: Option<Launch>, start: Start, out: &mut Out) -> Launched {
        // Nothing of the user's runs until the account reads with a password (or there is no helper): it may
        // have none yet, which any program of the user could then set (see `crate::setup::wizard`).
        if self.setup.holds_programs() {
            return Launched::No;
        }
        let request = LaunchRequest { entry: entry.clone(), command, start };
        let launched = self.session.launch(request, self.library_view.library(), self.prefs.settings(), &self.clock, out);
        match launched {
            Launched::Yes => out.effects.push(Effect::Save(Save::Resume(self.resume()))),
            Launched::Instead(Instead::App(b)) => self.show_app(b),
            Launched::Instead(Instead::Group) if self.library_view.reveal(&entry) => self.show_app(BuiltinApp::Library),
            Launched::Instead(Instead::Show) => self.show(&entry, out),
            Launched::Instead(Instead::Power(act)) => self.on_power(act, crate::power::Asker::Tools, out),
            Launched::Instead(Instead::Group) | Launched::No => {}
        }
        launched
    }

    /// Enqueue was pressed on what the Library's details show. The entries are added to the running launch of
    /// their runner, or else launched (see [`crate::session::enqueue`]).
    pub(crate) fn enqueue(&mut self, out: &mut Out) {
        let Some(enqueued) = self.library_view.take_enqueued() else {
            return;
        };
        if self.session.enqueue(&enqueued, self.bottom.notice_mut(), self.clock.mono(), out) {
            return;
        }
        if enqueued.alone {
            // A file alone is opened as A opens it, which includes resuming where it was left.
            self.play(enqueued.entry, out);
        } else {
            let entry = self.library_view.entry_of_file(&enqueued.entry).unwrap_or(enqueued.entry);
            self.launch_asked(entry, Some(enqueued.runner.command_for(&enqueued.files)), out);
        }
    }
}
