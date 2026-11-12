//! Presses from touch, the mouse, the pad's A and, on a desktop, Enter, each from its own source. This is
//! a pure state machine. It is told what happens (down, moved, up, a timer fired) and answers with what to
//! do: events for the state, and timers to arm or disarm, which the caller runs on its event loop. It
//! appends them to a list the caller keeps, so that input allocates nothing once that list has room.
//!
//! A press is a tap until its hold timer fires. A tap acts on release, if the release is still on its
//! target. Once the timer fires, the press is held: it repeats or gets one long press, as its target's
//! hold says, and the release only lifts it.
//!
//! What a finger along a target sets is the target's drag ([`Drag`]). A finger on a target that slides a
//! control may become a slide, by being held there briefly or moved sideways, or at once if the target
//! says so. The slider then comes up under it and follows it. A finger on a level's target sets the level
//! where it is, and follows it. In a scrolled list, where a finger may also mean to drag the list, it
//! waits: its first move past [`DRAG_START`] decides, sideways setting the level and up or down dragging
//! the list, and let go before that, it sets the level where it came down.
//!
//! A finger on a scrolled list that moves up or down past [`DRAG_START`] drags the list instead, and the
//! row under it is let go without a tap. Only a list that scrolls, with more rows than fit, marks its
//! targets as in it (see `toolkit::scroll`); one whose rows fit leaves them plain targets. If it is let go while moving, the list flings on, slowing down,
//! until it stops or reaches an end.
//!
//! Last, a finger that came down where the screen lets fingers point (its view's point area, see
//! `toolkit::FrameOut`), on a target without a drag, and would still tap, starts pointing when it moves
//! past [`POINT_START`] (see clamshell-state's `touch`). On nothing, where there is no tap to keep, the
//! distance is [`BLANK_POINT_START`]. That finger and the other fingers tapping there are let go without
//! a tap and go to the touchpad. So do fingers that come down there while it points, until no finger has
//! been on it for [`POINT_IDLE`].
//!
//! A finger or the mouse that comes down while the screens are off or just came back is the wake-up
//! ([`Input::wake`]): it presses nothing and does nothing until it lifts.
//!
//! Positions are in the surface's logical pixels; the target's track says what they mean.

use std::time::{Duration, Instant};

use clamshell_state::bottom::touch::{ContactPhase, Pointing};
use clamshell_state::levels::Level;
use clamshell_state::levels::slider::{Control, SLIDE_AFTER, SLIDE_MOVE};
use clamshell_state::{Event, Hold, Id, LevelEvent, ListEvent, PadRoute, PointerEvent, Slide, State};

use crate::gfx::Rect;
use crate::input::fling::{FLING_EVERY, Fling, Trail};
use crate::toolkit::scroll::InList;
use crate::toolkit::{Drag, Target, Track};

/// A finger on a list that moves this far up or down, in logical pixels, drags the list.
pub const DRAG_START: f32 = 12.0;

/// A finger that would tap starts pointing when it moves this far, in logical pixels.
pub const POINT_START: f32 = 24.0;
/// A finger on nothing, with no tap to keep, starts pointing when it moves this far. This is just past a
/// still finger's jitter.
pub const BLANK_POINT_START: f32 = 4.0;
/// How far off its target, in logical pixels, a finger may lift and still tap it.
pub const TOUCH_SLACK: f32 = 12.0;

/// The keyboard points until no finger has pointed for this long.
pub const POINT_IDLE: Duration = Duration::from_millis(1000);

/// A press held this long is a hold: keys start repeating, modifiers lock.
pub const LONG_PRESS: Duration = Duration::from_millis(450);
/// The key repeat interval while held: 25 per second.
pub const REPEAT: Duration = Duration::from_millis(40);
/// A finger kept on a key this long, within [`POINT_START`], holds it: the key goes down then rather than
/// at the lift, and stays down until the lift. It is short of [`LONG_PRESS`] so a held key in a game isn't
/// felt as late, and long enough that a finger starting to point has moved past [`POINT_START`] first.
pub const KEY_HOLD: Duration = Duration::from_millis(150);

/// Turns the compositor's event times, in milliseconds on its monotonic clock, into instants. It
/// measures from the earliest base seen, since an event handled late only looks later. So a batch of
/// events handled at once keeps the times they happened at, which a fling's speed needs.
#[derive(Debug, Default)]
pub struct EventClock {
    base: Option<(Instant, u32)>,
}

impl EventClock {
    pub fn at(&mut self, ms: u32) -> Instant {
        let now = Instant::now();
        if let Some((base, base_ms)) = self.base {
            let at = base + Duration::from_millis(u64::from(ms.wrapping_sub(base_ms)));
            if at <= now {
                return at;
            }
        }
        // This is the first event, or it came sooner than the base says, so the base was handled late.
        self.base = Some((now, ms));
        now
    }
}

/// Where a press comes from: each touch point, the mouse, the pad's A, or Enter on a desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Touch(i32),
    Mouse,
    PadA,
    Enter,
}

/// The timers: the hold, for a long press or key repeat; the wait before a slide; a fling's steps; and
/// pointing going idle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Timer {
    Hold,
    Slide,
    /// A fling's next step.
    Fling,
    /// The keyboard's pointing goes idle (see [`POINT_IDLE`]).
    Pointing,
    /// A finger has been on a key for [`KEY_HOLD`].
    KeyHold,
}

/// What the caller does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Applies the event to the state.
    Emit(Event),
    /// Starts or restarts the source's timer, to call [`Input::timer`] after the duration.
    Arm(Source, Timer, Duration),
    /// Stops the source's timer, if it runs.
    Disarm(Source, Timer),
    /// A finger pointing on the keyboard came down, moved or lifted at this position. The caller makes it
    /// a contact for the virtual touchpad.
    Point(Source, ContactPhase, (f32, f32)),
}

/// How a press ends. On release a tap acts. A press is cancelled when the touch was taken away or the pad
/// left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Release,
    Cancel,
}

/// What a press is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Gesture {
    /// Acts on release.
    Tap,
    /// The hold timer acted with a long press or a repeat, so the release only lifts.
    Held,
    /// On a target that slides a control. It becomes a slide when held or moved sideways, and otherwise a
    /// tap.
    /// `down_x` and `x` are where it came down and where it is now, along the track.
    PendingSlide { control: Control, down_x: f32, x: f32, track: Track },
    /// Moving the slider. The target was let go as the slide started, and the release ends the slide.
    Sliding { track: Track },
    /// Setting a level row. Holding it still doesn't long-press, and the release focuses it as a tap
    /// does.
    LevelDrag { level: Level, track: Track },
    /// On a level row in a scrolled list, before the first move decides between setting the level and
    /// dragging the list. Let go, it sets the level where it came down, as a tap.
    PendingLevel { level: Level, track: Track },
    /// Dragging a list. `y` is where the finger was last.
    Dragging { list: InList, y: f32 },
    /// Pointing on the keyboard, as a touchpad finger.
    Pointing,
    /// Came down while the screens were off or had just come back: it is the wake-up and does nothing
    /// until it lifts.
    Waking,
}

/// A press in progress on the target it started on. It keeps where it came down, the list the target is
/// in, and the finger's last positions for a fling's speed.
#[derive(Debug, Clone, PartialEq)]
struct Press {
    id: Id,
    /// Whether it is on nothing ([`Id::Blank`]): it has no tap to keep.
    blank: bool,
    /// Whether it may point: a finger that came down where the screen lets fingers point, on a target
    /// without a drag.
    points: bool,
    /// What holding it does, as its target said.
    hold: Hold,
    /// Where the target is, for a finger or the mouse. It is `None` for the pad's A and Enter, and on
    /// nothing.
    rect: Option<Rect>,
    gesture: Gesture,
    down: (f32, f32),
    at: (f32, f32),
    list: Option<InList>,
    trail: Trail,
}

impl Press {
    /// A press of the pad's A or Enter on `id`, which has no place and doesn't point.
    fn of_pad(id: Id, hold: Hold, now: Instant) -> Press {
        Press {
            id,
            blank: false,
            points: false,
            hold,
            rect: None,
            gesture: Gesture::Tap,
            down: (0.0, 0.0),
            at: (0.0, 0.0),
            list: None,
            trail: Trail::new(now, 0.0),
        }
    }

    /// A press of a finger or the mouse at `at` on `target`, or on nothing.
    fn of_touch(target: Option<&Target>, points: bool, gesture: Gesture, at: (f32, f32), now: Instant) -> Press {
        let (id, hold, rect, list) = match target {
            Some(t) => (t.id.clone(), t.hold, Some(t.rect), t.list),
            None => (Id::Blank, Hold::Long, None, None),
        };
        let points = points && target.is_none_or(|t| t.drag.is_none());
        Press { id, blank: target.is_none(), points, hold, rect, gesture, down: at, at, list, trail: Trail::new(now, at.1) }
    }

    /// Whether it is still on its target. The mouse must be exactly on it, and a finger within
    /// [`TOUCH_SLACK`] of it, since a finger rolls a little off a key as it lifts. Nothing is never a
    /// target.
    fn on_target(&self, source: Source) -> bool {
        if self.blank {
            return false;
        }
        let slack = if matches!(source, Source::Touch(_)) { TOUCH_SLACK } else { 0.0 };
        self.rect.is_none_or(|r| Rect::new(r.x - slack, r.y - slack, r.w + 2.0 * slack, r.h + 2.0 * slack).contains(self.at.0, self.at.1))
    }

    /// A key (a target that repeats) is typed now, rather than when let go: it is held from here, so its
    /// release types nothing more and it never points. The pad's A types it as A goes down; a finger, once it
    /// held it for [`KEY_HOLD`].
    fn strike_key(&mut self, out: &mut Vec<Action>) {
        if self.hold == Hold::Repeat {
            self.gesture = Gesture::Held;
            out.push(Action::Emit(PointerEvent::Activate(self.id.clone()).into()));
        }
    }

    /// Whether it may point now: a finger that would still tap, where pointing is allowed.
    fn may_point(&self, source: Source) -> bool {
        matches!(source, Source::Touch(_)) && self.gesture == Gesture::Tap && self.points
    }
}

/// The presses in progress, one per source, and a fling.
#[derive(Debug, Default)]
pub struct Input {
    presses: Vec<(Source, Press)>,
    /// A list moving on after a drag. It uses the timer of the source that dragged it.
    fling: Option<(Source, Fling)>,
    /// The keyboard's pointing going idle. It uses the timer of the finger that pointed last.
    idle: Option<Source>,
}

impl Input {
    fn get(&mut self, source: Source) -> Option<&mut Press> {
        self.presses.iter_mut().find(|(s, _)| *s == source).map(|(_, p)| p)
    }

    pub fn pressed(&self, source: Source) -> bool {
        self.presses.iter().any(|(s, _)| *s == source)
    }

    /// Whether a slide is pending or moving. There is only one slider, so another finger on a control
    /// meanwhile taps.
    fn sliding(&self) -> bool {
        self.presses.iter().any(|(_, p)| matches!(p.gesture, Gesture::PendingSlide { .. } | Gesture::Sliding { .. }))
    }

    /// The pad's A or Enter on the focused target, which is a plain press; `hold` is the target's.
    pub fn press(&mut self, source: Source, id: Id, hold: Hold, now: Instant, out: &mut Vec<Action>) {
        if self.pressed(source) {
            return;
        }
        let mut press = Press::of_pad(id.clone(), hold, now);
        out.extend([Action::Emit(PointerEvent::Down(id, None).into()), Action::Arm(source, Timer::Hold, LONG_PRESS)]);
        press.strike_key(out);
        self.presses.push((source, press));
    }

    /// A finger or the mouse comes down on `target`, or on nothing (where the screen's view says a press
    /// on nothing counts), at (`x`, `y`). With `points`, it came down where the screen lets fingers point.
    /// Touch hides the pad's focus ring and stops a fling.
    pub fn touch(&mut self, source: Source, target: Option<&Target>, points: bool, (x, y): (f32, f32), now: Instant, out: &mut Vec<Action>) {
        if self.pressed(source) {
            return;
        }
        self.stop_fling(out);
        let (gesture, at_once) = match target.and_then(|t| t.drag) {
            Some(Drag::Slide { control, track, at_once }) if !self.sliding() => {
                let at = track.along(x);
                (Gesture::PendingSlide { control, down_x: at, x: at, track }, at_once)
            }
            Some(Drag::Level(level, track)) if target.is_some_and(|t| t.list.is_some()) => (Gesture::PendingLevel { level, track }, false),
            Some(Drag::Level(level, track)) => (Gesture::LevelDrag { level, track }, false),
            _ => (Gesture::Tap, false),
        };
        let press = Press::of_touch(target, points, gesture, (x, y), now);
        let hold_key = press.hold == Hold::Repeat && gesture == Gesture::Tap;
        let down = PointerEvent::Down(press.id.clone(), target.and_then(|t| t.item));
        self.presses.push((source, press));
        out.extend([Action::Emit(PointerEvent::HideFocus.into()), Action::Emit(down.into())]);
        match gesture {
            // A row with nothing to tap slides at once from where the finger came down. A touch without
            // moving changes nothing.
            Gesture::PendingSlide { .. } if at_once => {
                if let Some((_, press)) = self.presses.last_mut() {
                    Self::start_slide(press, out);
                }
            }
            Gesture::PendingSlide { .. } => {
                out.push(Action::Arm(source, Timer::Hold, LONG_PRESS));
                out.push(Action::Arm(source, Timer::Slide, SLIDE_AFTER));
            }
            Gesture::LevelDrag { level, track } => out.push(Action::Emit(LevelEvent::Set(level, track.value_at(x)).into())),
            _ => out.push(Action::Arm(source, Timer::Hold, LONG_PRESS)),
        }
        // A key is typed at the lift, as a tap, or once held for KEY_HOLD.
        if hold_key {
            out.push(Action::Arm(source, Timer::KeyHold, KEY_HOLD));
        }
    }

    /// A finger comes down at `at` where the screen lets fingers point, while it points, on a target
    /// without a drag or on nothing. The finger points too, and its target isn't pressed.
    pub fn point(&mut self, source: Source, at: (f32, f32), now: Instant, out: &mut Vec<Action>) {
        if self.pressed(source) {
            return;
        }
        self.stop_fling(out);
        out.extend(self.idle.take().map(|s| Action::Disarm(s, Timer::Pointing)));
        self.presses.push((source, Press::of_touch(None, true, Gesture::Pointing, at, now)));
        out.push(Action::Point(source, ContactPhase::Down, at));
    }

    /// A finger or the mouse comes down at `at` while the screens are off or just came back
    /// ([`State::press_wakes`]). It presses nothing, so it wakes the screens, and does nothing else until
    /// it lifts: no tap, long press, level, slide, list drag or pointing.
    pub fn wake(&mut self, source: Source, at: (f32, f32), now: Instant, out: &mut Vec<Action>) {
        if self.pressed(source) {
            return;
        }
        self.presses.push((source, Press::of_touch(None, false, Gesture::Waking, at, now)));
        out.push(Action::Emit(PointerEvent::Down(Id::Blank, None).into()));
    }

    /// The fingers tapping keys start pointing, because one moved far enough. Each is let go without
    /// typing and comes down on the touchpad where it is.
    fn start_pointing(&mut self, out: &mut Vec<Action>) {
        out.extend(self.idle.take().map(|s| Action::Disarm(s, Timer::Pointing)));
        for (source, press) in self.presses.iter_mut().filter(|(s, p)| p.may_point(*s)) {
            press.gesture = Gesture::Pointing;
            out.push(Action::Disarm(*source, Timer::Hold));
            out.push(Action::Disarm(*source, Timer::KeyHold));
            out.push(Action::Emit(PointerEvent::Up(press.id.clone()).into()));
            out.push(Action::Point(*source, ContactPhase::Down, press.at));
        }
    }

    /// Starts a pending slide. The target is let go, as a list's row is when the list is dragged, and the
    /// slider comes up under the finger.
    fn start_slide(press: &mut Press, out: &mut Vec<Action>) {
        let Gesture::PendingSlide { control, x, track, .. } = press.gesture else {
            return;
        };
        press.gesture = Gesture::Sliding { track };
        out.extend([Action::Emit(PointerEvent::Up(press.id.clone()).into()), Action::Emit(Slide::Start { control, x, width: track.w }.into())]);
    }

    /// Ends a fling, if one is on.
    fn stop_fling(&mut self, out: &mut Vec<Action>) {
        out.extend(self.fling.take().map(|(source, _)| Action::Disarm(source, Timer::Fling)));
    }

    /// A finger or the mouse moved to (`x`, `y`). A pending slide may start, and the slider or a level
    /// row follows. A tap on a list that moves far enough up or down becomes a drag, which the list
    /// follows.
    pub fn moved(&mut self, source: Source, (x, y): (f32, f32), now: Instant, out: &mut Vec<Action>) {
        let Some(press) = self.get(source) else {
            return;
        };
        press.trail.follow(now, y);
        press.at = (x, y);
        let (dx, dy) = ((x - press.down.0).abs(), (y - press.down.1).abs());
        // A level row waiting for its first move: sideways, it sets the level from here on.
        if let Gesture::PendingLevel { level, track } = press.gesture
            && dx >= DRAG_START
            && dx > dy
        {
            press.gesture = Gesture::LevelDrag { level, track };
            return out.push(Action::Emit(LevelEvent::Set(level, track.value_at(x)).into()));
        }
        if let (Gesture::Tap | Gesture::PendingLevel { .. }, Some(list)) = (press.gesture, press.list)
            && dy >= DRAG_START
        {
            press.gesture = Gesture::Dragging { list, y };
            let rows = -(y - press.down.1) / list.row_h;
            return out.extend([
                Action::Disarm(source, Timer::Hold),
                Action::Emit(PointerEvent::Up(press.id.clone()).into()),
                Action::Emit(ListEvent::Scroll(list.list, rows).into()),
            ]);
        }
        // Pointing is checked last, after the gestures that move something of their own.
        let start = if press.blank { BLANK_POINT_START } else { POINT_START };
        if press.may_point(source) && (x - press.down.0).hypot(y - press.down.1) >= start {
            return self.start_pointing(out);
        }
        match &mut press.gesture {
            Gesture::Dragging { list, y: last } => {
                let rows = -(y - *last) / list.row_h;
                *last = y;
                out.push(Action::Emit(ListEvent::Scroll(list.list, rows).into()));
            }
            Gesture::PendingSlide { down_x, x: at, track, .. } => {
                *at = track.along(x);
                if (*at - *down_x).abs() >= SLIDE_MOVE {
                    out.push(Action::Disarm(source, Timer::Slide));
                    Self::start_slide(press, out);
                }
            }
            Gesture::Sliding { track } => out.push(Action::Emit(Slide::To { x: track.along(x) }.into())),
            Gesture::LevelDrag { level, track } => out.push(Action::Emit(LevelEvent::Set(*level, track.value_at(x)).into())),
            Gesture::Pointing => out.push(Action::Point(source, ContactPhase::Move, (x, y))),
            Gesture::Tap | Gesture::Held | Gesture::PendingLevel { .. } | Gesture::Waking => {}
        }
    }

    /// The source's `timer` fired at `now`. A hold repeats or long-presses, as the target's hold says. The slide timer starts the slide, and the fling timer steps a fling.
    pub fn timer(&mut self, source: Source, timer: Timer, state: &State, now: Instant, out: &mut Vec<Action>) {
        if timer == Timer::Fling {
            return self.fling_step(state, now, out);
        }
        if timer == Timer::Pointing {
            self.idle = None;
            if !self.presses.iter().any(|(_, p)| p.gesture == Gesture::Pointing) {
                out.push(Action::Emit(Pointing::Idle.into()));
            }
            return;
        }
        let Some(press) = self.get(source) else {
            return;
        };
        match timer {
            Timer::Slide => return Self::start_slide(press, out),
            Timer::KeyHold => {
                if press.gesture == Gesture::Tap {
                    press.strike_key(out);
                }
                return;
            }
            Timer::Fling | Timer::Pointing => return,
            // The slide's timer is the shorter one, so the hold comes first only if that one couldn't run.
            Timer::Hold if matches!(press.gesture, Gesture::PendingSlide { .. }) => {
                out.push(Action::Disarm(source, Timer::Slide));
                Self::start_slide(press, out);
            }
            Timer::Hold
                if matches!(
                    press.gesture,
                    Gesture::LevelDrag { .. } | Gesture::PendingLevel { .. } | Gesture::Dragging { .. } | Gesture::Pointing | Gesture::Waking
                ) =>
            {
                return;
            }
            Timer::Hold => {}
        }
        if press.gesture == Gesture::Tap {
            press.gesture = Gesture::Held;
        }
        match press.hold {
            Hold::Repeat => {
                out.push(Action::Emit(PointerEvent::Activate(press.id.clone()).into()));
                out.push(Action::Arm(source, Timer::Hold, REPEAT));
            }
            Hold::Long => out.push(Action::Emit(PointerEvent::LongPress(press.id.clone()).into())),
        }
    }

    /// A fling's step (see [`Fling::step`]).
    fn fling_step(&mut self, state: &State, now: Instant, out: &mut Vec<Action>) {
        let Some((source, fling)) = self.fling.as_mut() else {
            return;
        };
        let (rows, goes_on) = fling.step(state, now);
        out.push(Action::Emit(ListEvent::Scroll(fling.list, rows).into()));
        if goes_on {
            out.push(Action::Arm(*source, Timer::Fling, FLING_EVERY));
        } else {
            self.fling = None;
        }
    }

    /// A press ends at `now`. A tap activates unless it was cancelled, a hold has already acted, a slide
    /// ends, and a drag let go while moving flings on.
    pub fn up(&mut self, source: Source, end: End, state: &State, now: Instant, out: &mut Vec<Action>) {
        let Some(at) = self.presses.iter().position(|(s, _)| *s == source) else {
            return;
        };
        let (_, press) = self.presses.remove(at);
        out.push(Action::Disarm(source, Timer::Hold));
        if press.hold == Hold::Repeat {
            out.push(Action::Disarm(source, Timer::KeyHold));
        }
        // The key was let go when it began pointing. Once the last finger is off, pointing goes idle
        // after a while.
        if press.gesture == Gesture::Pointing {
            out.push(Action::Point(source, ContactPhase::Up, press.at));
            if !self.presses.iter().any(|(_, p)| p.gesture == Gesture::Pointing) {
                self.idle = Some(source);
                out.push(Action::Arm(source, Timer::Pointing, POINT_IDLE));
            }
            return;
        }
        if let Gesture::Dragging { list, .. } = press.gesture {
            // The row was let go when the drag began.
            if let Some(fling) = Fling::after_drag(list, &press.trail, end == End::Release, state, now) {
                self.fling = Some((source, fling));
                out.push(Action::Arm(source, Timer::Fling, FLING_EVERY));
            }
            return;
        }
        // The target was let go when the slide began.
        if let Gesture::Sliding { .. } = press.gesture {
            out.push(Action::Emit(Slide::End.into()));
            return;
        }
        let activates = match press.gesture {
            Gesture::PendingSlide { .. } => {
                out.push(Action::Disarm(source, Timer::Slide));
                true
            }
            // A tap let go off its target doesn't count.
            Gesture::Tap => press.on_target(source),
            Gesture::LevelDrag { .. } => true,
            // Not moved: a tap on the level row sets it where the finger came down.
            Gesture::PendingLevel { level, track } => {
                out.push(Action::Emit(LevelEvent::Set(level, track.value_at(press.down.0)).into()));
                true
            }
            Gesture::Held | Gesture::Sliding { .. } | Gesture::Dragging { .. } | Gesture::Pointing | Gesture::Waking => false,
        };
        if activates && end == End::Release {
            out.push(Action::Emit(PointerEvent::Activate(press.id.clone()).into()));
        }
        out.push(Action::Emit(PointerEvent::Up(press.id).into()));
    }

    /// All touch points gone without a tap (cancelled, or the touch device went away).
    pub fn cancel_touches(&mut self, state: &State, out: &mut Vec<Action>) {
        let now = Instant::now();
        while let Some(source) = self.presses.iter().map(|(s, _)| *s).find(|s| matches!(s, Source::Touch(_))) {
            self.up(source, End::Cancel, state, now, out);
        }
    }

    /// The pad was routed to `route`. If that is away from ClamShell's screens while A is held on a
    /// target, A's release won't come here, so the press ends now. Otherwise the target would stay
    /// pressed, and a key would keep repeating.
    pub fn pad_route(&mut self, route: PadRoute, state: &State, out: &mut Vec<Action>) {
        if route != PadRoute::Ui && self.pressed(Source::PadA) {
            self.up(Source::PadA, End::Cancel, state, Instant::now(), out);
        }
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests;
