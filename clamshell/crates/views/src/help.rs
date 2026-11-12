//! Help, shown on the main screen (see `clamshell_state::help`): its lines in two columns, the buttons on
//! the left and touch and what is good to know on the right, scrolled together by a finger, the wheel,
//! or the pad's shoulders (a page) and triggers (an end). Close, at the right of the title, or B, closes it.

use std::fmt;

use clamshell_state::help::{self, Line, Name};
use clamshell_state::{Event, Id, ListEvent, ListId, State};

use clamshell_ui::gfx::{Align, Keep, Rect};
use clamshell_ui::toolkit::format::Fmt;
use clamshell_ui::toolkit::scroll::Scrolled;
use clamshell_ui::toolkit::style::{self, Text, Tone};
use clamshell_ui::toolkit::{Frame, PadMove};

/// A line's height, as a multiple of its text's size.
const LINE_H: f32 = 1.55;
/// A row's name's width, as a fraction of its column's.
const NAME_W: f32 = 0.43;

/// The view, over all of `screen`.
pub(super) fn app(f: &mut Frame, screen: Rect) {
    let (pad, body) = (f.pad(), f.text(Text::Body));
    let (small, heading) = (f.text(Text::Small), f.text(Text::Heading));
    let mut area = style::content(screen).inset(pad);
    // The title, and Close at the right of its line.
    let mut title = area.top_line(heading);
    let close = title.take_right(f.c.text_width(body, "Close") + body * 1.2);
    f.c.text_fit(title, heading, Tone::Normal, "Help", Keep::Start);
    area.take_top(heading * 1.5 + small * 1.2);
    let row_h = small * LINE_H;
    // Whole lines only, so none shows cut at the bottom.
    area.h = (area.h / row_h).floor() * row_h;
    let rows = Scrolled::begin(f, ListId::Help, area, row_h, help::rows());
    let (mut left, mut right) = (help::left().skip(rows.shown().start), help::right().skip(rows.shown().start));
    for i in rows.shown() {
        let mut row = rows.row(i);
        let mut first = row.take_left(row.w / 2.0);
        first.take_right(pad);
        row.take_left(pad);
        if let Some(line) = left.next() {
            draw(f, first, small, line);
        }
        if let Some(line) = right.next() {
            draw(f, row, small, line);
        }
    }
    rows.end(f, area.right() + pad * 0.5);

    f.start(Id::CloseHelp);
    f.back(Id::CloseHelp);
    f.text_button(Id::CloseHelp, close, body, Tone::Fn, "Close", Align::End);
    f.list_moves(moves);
}

/// One line in its column's `r`.
fn draw(f: &mut Frame, r: Rect, size: f32, line: Line) {
    let inner = r.inset(size * 0.4);
    match line {
        Line::Heading(text) => {
            f.c.text_fit(Rect::new(inner.x, r.y, inner.w, r.h), size, Tone::Normal, text, Keep::Start);
        }
        Line::Gap => {}
        Line::Row { name, text } => {
            let name_w = inner.w * NAME_W;
            let label = Fmt::<64>::of(format_args!("{}", Named(name)));
            f.c.text_fit(Rect::new(inner.x, r.y, name_w, r.h), size, Tone::Dim, &label, Keep::Start);
            f.c.text_fit(Rect::new(inner.x + name_w, r.y, inner.w - name_w, r.h), size, Tone::Normal, text, Keep::Start);
        }
    }
}

/// A row's name as Help writes it: a control's inputs, Home's combinations with "Home + ".
struct Named(Name);

impl fmt::Display for Named {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Name::None => Ok(()),
            Name::Text(text) => out.write_str(text),
            Name::Home => out.write_str("Home"),
            Name::HomeWith(row) => {
                out.write_str("Home + ")?;
                row.label(out)
            }
            Name::Pad(row) => row.label(out),
        }
    }
}

/// The pad's moves over Help: a shoulder a page, a trigger to an end, the wheel by its notches. The
/// D-pad goes by direction from Close, down to the second screen.
fn moves(s: &State, m: PadMove) -> Option<Option<Event>> {
    let visible = s.lists().scroll(ListId::Help).visible().unwrap_or(1.0).floor().max(1.0);
    let rows = match m {
        PadMove::Dir(_) => return None,
        PadMove::Page(n) => n as f32 * visible,
        PadMove::End(n) => n as f32 * help::rows() as f32,
        PadMove::Scroll(n) => n as f32,
    };
    Some(Some(ListEvent::Scroll(ListId::Help, rows).into()))
}
