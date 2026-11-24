//! The Power tab. The top row shows the level and what the battery is doing (drain and time left),
//! beside tiles for the battery's settings: the charge limit, and when the device sleeps without input
//! on battery and on the charger, which their corner notes say (when the screens dim and go off is on
//! the brightness tab). The tiles are drawn and stepped as in the settings grid. Below is the charge over
//! the last day, from UPower's history, with charging in green.
//!
//! Then comes what is using the machine now, as many programs as fit: the busiest first, then idle ones
//! that hold a lot of memory. Each row has a bar for its share of the work, and its CPU, GPU and memory.
//! The battery reports only its total drain, so programs are ranked by work, not watts. Tapping a row,
//! other than the system's, opens its menu in place of the tab, with Quit and Force kill.
//!
//! Along the bottom are Sleep, Restart and Shut down (see [`clamshell_state::power`]). Restart and Shut
//! down read "Tap again to restart" while they wait for the second tap. The Library's Tools entries of
//! the same names say the same ([`act_label`]).

use clamshell_state::PowerId;
use clamshell_state::power::{PowerAct, PowerStage};
use clamshell_state::settings::Setting;
use clamshell_state::status::battery::Group;
use clamshell_state::{Id, State};

use clamshell_ui::gfx::{Align, Keep, LINE, Rect};
use clamshell_ui::toolkit::Frame;
use clamshell_ui::toolkit::format::Fmt;
use clamshell_ui::toolkit::style::{self, Look, SURFACE, SURFACE_HI, Tone};
use clamshell_ui::toolkit::widgets::{self, HeaderRight};

use super::format::{Bytes, Duration, MaybeShare, Share};

/// The top row's height, and the sizes of the level and the other text, as fractions of the area's
/// height. The text is a little smaller than other tabs' body text so that the figures fit.
const TOP_H: f32 = 0.22;
/// The settings tiles beside the level, and a tile's width as a fraction of the row's, a little
/// narrower than the settings grid's so that the drain ("Discharging · 12.3 W") fits beside three.
const TILES: [Setting; 3] = [Setting::ChargeLimit, Setting::SleepOnBattery, Setting::SleepOnCharger];
const TILE_W: f32 = 0.2;
/// A tile's height as a fraction of the area's height, the same as the settings grid's.
const TILE_H: f32 = 0.19;
const LEVEL: f32 = 0.075;
const TEXT_SIZE: f32 = 0.036;
/// The graph's height as a fraction of the area's height, and the line's width.
const GRAPH_H: f32 = 0.28;
const STROKE: f32 = 2.0;
/// A program row's height as a fraction of the area's height, and its name column as a fraction of the
/// width.
const ROW_H: f32 = 0.072;
/// The height of the row of Sleep, Restart and Shut down, as a fraction of the area's height.
const ACTS_H: f32 = 0.09;
const NAME_W: f32 = 0.3;
/// The size of secondary text (the list's title and the figures), as a fraction of the text size.
const SMALL: f32 = 0.85;
/// The history's span, in seconds.
const SPAN: f32 = 24.0 * 3600.0;

pub(super) fn draw(f: &mut Frame) {
    let s = f.s;
    if let Some(group) = s.sys().spender_menu() {
        return spender_menu(f, group);
    }
    let body = f.body();
    let pad = f.pad();
    let mut rest = style::content(body);
    let size = f.body().h * TEXT_SIZE;
    let top = rest.take_top(f.body().h * TOP_H);
    top_line(f, top, f.body().h);

    let graph = rest.take_top(f.body().h * GRAPH_H);
    let graph = Rect::new(graph.x, graph.y + pad * 0.5, graph.w, graph.h - pad * 1.5);
    history(f, graph, size);

    acts(f, rest.take_bottom(f.body().h * ACTS_H), size);

    // What is using the machine, as many programs as fit.
    let title_y = rest.y + pad * 0.3;
    f.c.text(rest.x, title_y, size * SMALL, Tone::Dim, "Using the machine now");
    let list = Rect::new(rest.x, title_y + size * 1.6, rest.w, rest.y + rest.h - title_y - size * 1.6);
    let row_h = f.body().h * ROW_H;
    let rows = (list.h / row_h).floor().max(0.0) as usize;
    let spenders = &s.sys().battery().spenders;
    if spenders.is_empty() {
        f.c.text(list.x, list.y, size, Tone::Dim, "Measuring");
    }
    let total: f32 = spenders.iter().map(|p| p.load()).sum::<f32>().max(f32::EPSILON);
    // The figures' column is as wide as the widest figures can be, so that the bars line up.
    let figures_x = list.x + list.w - f.c.text_width(size * SMALL, "CPU 100% · GPU 100% · 999 MB");
    for (i, p) in spenders.iter().enumerate().take(rows) {
        let r = Rect::new(list.x, list.y + i as f32 * row_h, list.w, row_h);
        let row = |f: &mut Frame| {
            let name_w = r.w * NAME_W;
            f.c.text_fit(Rect::new(r.x, r.y, name_w - pad, r.h), size, Tone::Normal, p.name(s.library_view().library()), Keep::Start);
            let figures = Fmt::<64>::of(format_args!("CPU {} · GPU {} · {}", Share(p.cpu), MaybeShare(p.group.gpu_known().then_some(p.gpu)), Bytes(p.memory)));
            let figures_w = f.c.text_width(size * SMALL, &figures);
            // In smaller text, on the same line as the name.
            let ty = r.y + (r.h - size * LINE) / 2.0;
            f.c.text(r.x + r.w - figures_w, ty + size * 0.1, size * SMALL, Tone::Dim, &figures);
            let track = Rect::new(r.x + name_w, r.y + r.h * 0.42, figures_x - pad - r.x - name_w, r.h * 0.16);
            f.c.rounded(track, track.h / 2.0, SURFACE);
            let share = (p.load() / total).clamp(0.0, 1.0);
            if share > 0.0 {
                f.c.rounded(Rect::new(track.x, track.y, (track.w * share).max(track.h), track.h), track.h / 2.0, Tone::Normal);
            }
        };
        // The system's and the session's own processes can't be ended from here.
        if p.endable {
            f.button(Id::Power(PowerId::Spender(i as u16)), r, Look::ROW, row);
        } else {
            row(f);
        }
    }
}

/// Sleep, Restart and Shut down, side by side.
fn acts(f: &mut Frame, row: Rect, size: f32) {
    let w = row.w / PowerAct::ALL.len() as f32;
    for (i, act) in PowerAct::ALL.into_iter().enumerate() {
        let (label, tone) = act_label(f.s, act, Tone::Fn);
        f.text_button(Id::Power(PowerId::Act(act)), Rect::new(row.x + i as f32 * w, row.y, w, row.h), size, tone, label, Align::Center);
    }
}

/// What Sleep, Restart or Shut down says now, and in which tone: its name in `ready`; "Tap again to
/// restart" in red while it waits for the second tap; what is under way while programs close or logind
/// was asked, when the others are dim, as they then do nothing. The Power tab's buttons and the Library's
/// Tools entries both show this.
pub(super) fn act_label(s: &State, act: PowerAct, ready: Tone) -> (&'static str, Tone) {
    let name = match act {
        PowerAct::Sleep => "Sleep",
        PowerAct::Restart => "Restart",
        PowerAct::ShutDown => "Shut down",
    };
    match s.power_stage() {
        PowerStage::Confirming { act: waiting, .. } if waiting == act => {
            (if act == PowerAct::Restart { "Tap again to restart" } else { "Tap again to shut down" }, Tone::Stop)
        }
        PowerStage::Closing { act: going, .. } if going == act => ("Closing programs", Tone::Dim),
        PowerStage::Asked(going) if going == act => (if act == PowerAct::Restart { "Restarting" } else { "Shutting down" }, Tone::Dim),
        PowerStage::Closing { .. } | PowerStage::Asked(_) => (name, Tone::Dim),
        PowerStage::Ready | PowerStage::Confirming { .. } => (name, ready),
    }
}

/// A row's menu, opened by a tap on it, with Quit and Force kill. For a dock entry they act as in the
/// dock; for another program they act on its processes. The back arrow returns to the tab.
fn spender_menu(f: &mut Frame, group: &Group) {
    let s = f.s;
    let name = s.sys().battery().spenders.iter().find(|p| p.group == *group).map_or("", |p| p.name(s.library_view().library()));
    let area = widgets::header(f, Some(Id::Power(PowerId::Back)), name, false, HeaderRight::None);
    let items = [(Id::Power(PowerId::Quit), "Quit", Tone::Stop), (Id::Power(PowerId::ForceKill), "Force kill", Tone::Stop)];
    widgets::menu(f, area, items);
}

/// The level, with the state, drain and time left under it, and the settings tiles on the right.
fn top_line(f: &mut Frame, top: Rect, body_h: f32) {
    let s = f.s;
    let level_size = body_h * LEVEL;
    let size = body_h * TEXT_SIZE;
    let mut row = top;
    let tile_w = top.w * TILE_W;
    // The tiles are as tall as the settings grid's, with captions the same size, in the middle of the
    // row.
    let tile_h = body_h * TILE_H;
    for setting in TILES.into_iter().rev() {
        let column = row.take_right(tile_w);
        let tile = Rect::new(column.x, column.y + (column.h - tile_h) / 2.0, column.w, tile_h);
        super::settings::setting_tile(f, tile, setting);
    }
    // The level and two lines under it, in the middle of the row.
    let mut lines = Rect::new(row.x, row.y + (row.h - level_size * LINE - 2.0 * size * LINE) / 2.0, row.w - size, row.h);
    let Some(level) = s.sys().status().battery else {
        f.c.text_in(lines.take_top(level_size * LINE), size, Tone::Dim, "No battery", Align::Start);
        return;
    };
    let level = Fmt::<8>::of(format_args!("{level}%"));
    f.c.text_in(lines.take_top(level_size * LINE), level_size, Tone::High, &level, Align::Start);
    let (state, left) = drain(s);
    f.c.text_fit(lines.take_top(size * LINE), size, Tone::Normal, &state, Keep::Start);
    f.c.text_fit(lines.take_top(size * LINE), size, Tone::Dim, &left, Keep::Start);
}

/// What the battery is doing ("Discharging · 6.2 W", "Charging · 12.0 W", "Full"), and
/// the time left ("3 h 10 min left") when discharging.
fn drain(s: &State) -> (Fmt<64>, Fmt<64>) {
    let sys = s.sys();
    let state = match (sys.status().charging, sys.metrics().power_w) {
        (true, _) if sys.status().full => Fmt::of(format_args!("Full")),
        (true, Some(w)) if w.abs() > 0.05 => Fmt::of(format_args!("Charging · {:.1} W", w.abs())),
        (true, _) => Fmt::of(format_args!("Charging")),
        (false, Some(w)) => Fmt::of(format_args!("Discharging · {w:.1} W")),
        (false, None) => Fmt::of(format_args!("Discharging")),
    };
    let left = match (sys.status().charging, sys.metrics().minutes_left) {
        (false, Some(m)) => Fmt::of(format_args!("{} left", Duration(m))),
        _ => Fmt::of(format_args!("")),
    };
    (state, left)
}

/// The last day's charge, with 0, 50 and 100% as faint lines. The level is a line, green while charging,
/// carried on to now at the current level. The times go below.
fn history(f: &mut Frame, g: Rect, size: f32) {
    let s = f.s;
    let mut plot = g;
    let labels = plot.take_bottom(size * 1.4);
    for level in [0.0, 0.5, 1.0] {
        f.c.fill(Rect::new(plot.x, plot.y + plot.h * (1.0 - level), plot.w, 1.0), SURFACE_HI);
    }
    let small = size * 0.8;
    f.c.text_in(labels, small, Tone::Dim, "24 h ago", Align::Start);
    f.c.text_in(labels, small, Tone::Dim, "12 h", Align::Center);
    f.c.text_in(labels, small, Tone::Dim, "now", Align::End);
    if !s.sys().battery().has_history {
        f.c.text_in(plot, size, Tone::Dim, "No charge history from UPower", Align::Center);
        return;
    }
    let now = s.clock().unix() as f32;
    let x_at = |at: u64| plot.x + ((at as f32 - (now - SPAN)) / SPAN).clamp(0.0, 1.0) * plot.w;
    let y_at = |level: u8| plot.y + plot.h * (1.0 - f32::from(level) / 100.0);
    // A step line made of rectangles, since paths would allocate while drawing. It runs along at each
    // level, then up or down to the next.
    let step = |f: &mut Frame, from: (u64, u8), to: (u64, u8), charging: bool| {
        let tone = if charging { Tone::Go } else { Tone::Normal };
        let (x0, x1, y0, y1) = (x_at(from.0), x_at(to.0), y_at(from.1), y_at(to.1));
        f.c.fill(Rect::new(x0, y0 - STROKE / 2.0, (x1 - x0).max(STROKE), STROKE), tone);
        f.c.fill(Rect::new(x1 - STROKE / 2.0, y0.min(y1) - STROKE / 2.0, STROKE, (y1 - y0).abs() + STROKE), tone);
    };
    let history = &s.sys().battery().history;
    for pair in history.windows(2) {
        if let [a, b] = pair {
            step(f, (a.at, a.level), (b.at, b.level), a.charging);
        }
    }
    // From the last point to now, at the current level.
    if let (Some(last), Some(level)) = (history.last(), s.sys().status().battery) {
        step(f, (last.at, last.level), (s.clock().unix(), level), s.sys().status().charging);
    }
    if history.is_empty() {
        f.c.text_in(plot, size, Tone::Dim, "No changes recorded yet", Align::Center);
    }
}
