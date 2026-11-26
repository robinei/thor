//! The Device view, shown on the main screen in place of the Library (see `clamshell_state::setup`). It
//! has one row per setting, styled like the time tab's rows: Wi-Fi (opens its tab), the time zone (opens
//! the time tab), the password (typed in the second screen's editor and shown as dots there), remote
//! login, calibrating the sticks and triggers and the gyro, and calibrating the top screen's refresh rate. The last
//! button is Done at the first start and Close otherwise.
//!
//! The right side has the Controllers section: how many players there are, then every controller seen
//! with its player, a disconnected one dimmed (see `clamshell_state::device_view::controllers`). A tap
//! on a row, or the pad's left and right on it, steps its value; ‹› marks a value there is another to
//! step to. While the sticks and triggers are being calibrated, the right side shows what to do instead,
//! and draws each stick as a circle with its dot and the extremes reached so far, its trigger above it
//! as a bar the same way. Off the device, where there is no helper, the
//! password and remote login show as unavailable.

use clamshell_state::device_view::Refresh;
use clamshell_state::device_view::calibration::{Phase, Progress, StickAxis};
use clamshell_state::device_view::controllers::{ControllerEvent, Player};
use clamshell_state::{DeviceId, Event, Id, State};

use super::time::Name;
use clamshell_ui::gfx::{Align, Column, Keep, Rect};
use clamshell_ui::input::nav::Dir;
use clamshell_ui::toolkit::format::Fmt;
use clamshell_ui::toolkit::style::{self, Look, SURFACE_HI, Text, Tone};
use clamshell_ui::toolkit::widgets;
use clamshell_ui::toolkit::{Frame, PadMove, PadUse};

/// A row's height as a fraction of the screen's height, at most, and the rows' column width as a fraction
/// of its width. The left column's rows, with the gaps between their groups, count [`ROWS`] rows; they
/// are made smaller when that many don't fit.
const ROW_H: f32 = 0.085;
const ROWS_W: f32 = 0.5;
const ROWS: f32 = 9.0 + 3.0 * GAP;
/// The gap between groups of rows, as a fraction of a row.
const GAP: f32 = 0.3;
/// A stick's circle as a fraction of the right half's width, and the dot's radius as a fraction of the
/// circle's. A trigger's bar is as wide as the circle and as high as the dot.
const STICK: f32 = 0.36;
const DOT: f32 = 0.07;

/// The view, over all of `screen`.
pub(super) fn app(f: &mut Frame, screen: Rect) {
    let s = f.s;
    let device = s.device_view();
    let (pad, size) = (f.pad(), f.text(Text::Body));
    let area = style::content(screen).inset(pad);
    let small = f.text(Text::Small);
    let heading = f.text(Text::Heading);
    f.c.text_fit(area.top_line(heading), heading, Tone::Normal, "Device", Keep::Start);
    let top = heading * 1.5 + small * 2.2;
    let mut right = Rect::new(area.x, area.y + top, area.w, area.h - top);
    let mut rows = right.take_left(area.w * ROWS_W);
    // A gutter between the two columns, as the settings have, so their texts don't run together.
    rows.take_right(pad);
    right.take_left(pad);
    let row_h = (screen.h * ROW_H).min(rows.h / ROWS);
    let mut col = Column::new(rows);

    // Wi-Fi: the joined network, from the reading the bar's icon shows too.
    let wifi = col.take(row_h);
    let link = s.sys().status().wifi.as_ref();
    let value = match link {
        Some(link) => Fmt::<96>::of(format_args!("{}", link.ssid)),
        None => Fmt::of(format_args!("Not connected")),
    };
    let connected = link.is_some();
    f.start(Id::Device(DeviceId::Wifi));
    f.button(Id::Device(DeviceId::Wifi), wifi, Look::ROW, |f| widgets::value_row(f, wifi, size, "Wi-Fi", &value, connected));

    let zone = col.take(row_h);
    let name = match s.sys().time_zones().current.as_deref() {
        Some(current) => Fmt::<96>::of(format_args!("{}", Name(current))),
        None => Fmt::of(format_args!("Unknown")),
    };
    f.button(Id::Device(DeviceId::Zone), zone, Look::ROW, |f| widgets::value_row(f, zone, size, "Time zone", &name, true));

    // Unavailable, the rows are still there to tap, with their values dimmed; the state does nothing then.
    let account = s.setup().account();
    let password = col.take(row_h);
    let value = match (account.available(), account.password()) {
        (true, true) => "Set",
        (true, false) => "Not set",
        (false, _) => "Unavailable",
    };
    let set = account.available() && account.password();
    f.button(Id::Device(DeviceId::Password), password, Look::ROW, |f| widgets::value_row(f, password, size, "Password", value, set));
    let ssh = col.take(row_h);
    match (account.available(), account.password()) {
        (true, true) => widgets::switch_row(f, Id::Device(DeviceId::Ssh), ssh, size, "Remote login (ssh)", account.ssh()),
        (available, _) => {
            let value = if available { "Needs a password" } else { "Unavailable" };
            f.button(Id::Device(DeviceId::Ssh), ssh, Look::ROW, |f| widgets::value_row(f, ssh, size, "Remote login (ssh)", value, false));
        }
    }

    // The controller and the screen.
    col.skip(row_h * GAP);
    let calibration = col.take(row_h);
    let value = match (device.calibration(), device.calibration_failed(), device.calibrations().is_empty()) {
        (Some(_), _, _) => "Calibrating",
        (None, true, _) => "Not calibrated: again?",
        (None, false, false) => "Calibrated",
        (None, false, true) => "Calibrate",
    };
    f.button(Id::Device(DeviceId::Calibration), calibration, Look::ROW, |f| {
        widgets::value_row(f, calibration, size, "Sticks and triggers", value, device.calibration().is_none())
    });
    let gyro = col.take(row_h);
    f.button(Id::Device(DeviceId::Gyro), gyro, Look::ROW, |f| widgets::value_row(f, gyro, size, "Gyro (held still)", "Calibrate", true));
    let refresh = col.take(row_h);
    let (value, ok) = match device.refresh() {
        Refresh::Idle if s.profile().refresh_calibration.is_none() => (Fmt::<128>::of(format_args!("Unavailable")), false),
        Refresh::Idle => (Fmt::<128>::of(format_args!("Calibrate")), true),
        Refresh::Running(_) => (Fmt::of(format_args!("Calibrating (the bottom screen goes off)")), false),
        Refresh::Done(Ok(said)) => (Fmt::of(format_args!("{}", said.lines().last().unwrap_or("Calibrated"))), true),
        Refresh::Done(Err(why)) => (Fmt::of(format_args!("{}", why.lines().last().unwrap_or("Failed"))), false),
    };
    f.button(Id::Device(DeviceId::Refresh), refresh, Look::ROW, |f| widgets::value_row(f, refresh, size, "Top screen's refresh", &value, ok));

    // The library's tabs, folders, sources and runners, edited in the Library.
    col.skip(row_h * GAP);
    let library = col.take(row_h);
    f.button(Id::Device(DeviceId::EditLibrary), library, Look::ROW, |f| widgets::value_row(f, library, size, "Library", "Edit", true));

    col.skip(row_h * GAP);
    let end = col.take(row_h);
    let inner = Rect::new(end.x + size * 0.4, end.y, end.w - size * 0.8, end.h);
    f.back(Id::Device(DeviceId::Close));
    f.text_button(Id::Device(DeviceId::Close), inner, size, Tone::Fn, "Close", Align::Start);

    match device.calibration() {
        Some(p) => draw_calibration(f, right.inset(pad), p, size),
        None => controllers(f, right, row_h, size),
    }
}

/// The Controllers section over `area`: its heading, the count of players, and a row per controller.
fn controllers(f: &mut Frame, area: Rect, row_h: f32, size: f32) {
    let s = f.s;
    let c = s.device_view().controllers();
    let count = c.count();
    let mut col = Column::new(area);
    let heading = col.take(row_h);
    f.c.text_fit(heading.inset(size * 0.4), size, Tone::Normal, "Controllers", Keep::Start);
    // The pad's left and right step the row it is on.
    f.list_moves(moves);
    let first = f.targets_drawn();
    let players = col.take(row_h);
    let value = Fmt::<16>::of(format_args!("{}  ‹›", count.number()));
    f.button(Id::Device(DeviceId::Players), players, Look::ROW, |f| widgets::value_row(f, players, size, "Players", &value, true));
    for (i, controller) in c.list().iter().enumerate() {
        let row = col.take(row_h);
        let more = if count == Player::ONE { "" } else { "  ‹›" };
        let value = Fmt::<24>::of(format_args!("Player {}{more}", controller.player.number()));
        let id = Id::Device(DeviceId::Controller(i as u16));
        // A controller that isn't connected is dimmed, as a value that does nothing now.
        let tone = if controller.connected { Tone::high_if(true) } else { Tone::Dim };
        f.button(id, row, Look::ROW, |f| widgets::toned_value_row(f, row, size, &controller.name, &value, tone));
    }
    f.pad_use_since(first, PadUse::List);
    if c.list().is_empty() {
        let row = col.take(row_h);
        f.c.text_fit(row.inset(size * 0.4), size, Tone::Dim, "None seen yet", Keep::Start);
    }
}

/// What the pad's moves do on the Controllers section: left and right step the focused row's value; the
/// rest go by direction.
fn moves(s: &State, m: PadMove) -> Option<Option<Event>> {
    let by = match m {
        PadMove::Dir(Dir::Left) => -1,
        PadMove::Dir(Dir::Right) => 1,
        _ => return None,
    };
    match s.pointer().focus() {
        Some(Id::Device(DeviceId::Players)) => Some(Some(Event::Controller(ControllerEvent::StepCount(by)))),
        Some(Id::Device(DeviceId::Controller(i))) => Some(Some(Event::Controller(ControllerEvent::Step(*i, by)))),
        _ => None,
    }
}

/// A calibration in progress: what to do, and each trigger above its stick. A stick is a circle with its
/// dot and the extremes reached as a box; a trigger the same along a bar, its rest and full pull as the
/// box. The box is drawn once the rests are taken.
fn draw_calibration(f: &mut Frame, area: Rect, p: &Progress, size: f32) {
    let say = match p.phase {
        Phase::LetGo | Phase::Release => "Let go of the sticks and triggers",
        Phase::Turn => "Turn each stick around its edge",
        Phase::Pull => "Pull each trigger all the way",
    };
    f.c.text_fit(area.top_line(size), size, Tone::Normal, say, Keep::Start);
    let r = area.w * STICK / 2.0;
    let dot = r * DOT;
    let bar_y = area.y + size * 2.0;
    let cy = bar_y + dot * 2.0 + size + r;
    let taken = p.phase != Phase::LetGo;
    for (i, cx) in [area.x + area.w * 0.27, area.x + area.w * 0.73].into_iter().enumerate() {
        let (x, y) = (i * 2, i * 2 + 1);
        f.c.circle(cx, cy, r, SURFACE_HI);
        let to = |v: i32| (v - (p.min + p.max) / 2) as f32 / ((p.max - p.min) as f32 / 2.0) * r;
        if taken {
            let (ax, ay) = (axis(p, x), axis(p, y));
            let b = Rect::new(cx + to(ax.low), cy + to(ay.low), to(ax.high) - to(ax.low), to(ay.high) - to(ay.low));
            f.c.outline(b, 2.0, 2.0, Tone::Dim.color());
        }
        let now = |i: usize| p.now.get(i).copied().unwrap_or(0);
        f.c.circle(cx + to(now(x)), cy + to(now(y)), dot, Tone::Accent.color());

        // The trigger, along a bar as wide as the stick's circle.
        let bar = Rect::new(cx - r, bar_y, r * 2.0, dot * 2.0);
        f.c.rounded(bar, dot, SURFACE_HI);
        let (min, max) = p.trigger_ranges.get(i).copied().unwrap_or((0, 0));
        // A trigger the controller doesn't have is the bar alone.
        if max > min {
            let along = |v: i32| bar.x + (v - min).clamp(0, max - min) as f32 / (max - min) as f32 * bar.w;
            let t = p.triggers.get(i).copied().unwrap_or_default();
            if taken {
                f.c.outline(Rect::new(along(t.rest), bar.y, along(t.full) - along(t.rest), bar.h), 2.0, 2.0, Tone::Dim.color());
            }
            f.c.circle(along(p.pulled.get(i).copied().unwrap_or(min)), bar.y + dot, dot, Tone::Accent.color());
        }
    }
}

fn axis(p: &Progress, i: usize) -> StickAxis {
    p.seen.get(i).copied().unwrap_or_default()
}
