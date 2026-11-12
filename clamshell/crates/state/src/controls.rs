//! ClamShell's own controls as tables, each row with what it does: Home and its combinations, and the
//! pad's buttons on ClamShell's screens. The pad's router and navigator (crates/system/src/input/pad) go
//! by them, and Help shows them (see `BuiltinApp::Help`), so a control added here is both done and
//! listed.

use std::fmt::{self, Write};

use crate::HardwareKey;
use crate::keymap::{Button, Dir, Input, Side};
use crate::nav::pad::PadInput;

/// What Home does on its own, let go without a combination ([`crate::Event::HomeTap`]).
pub const HOME: &str = "the Library";

/// What a combination with Home does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeAction {
    /// The key's action ([`crate::Event::HardwareKey`]).
    Key(HardwareKey),
    /// Moves the pad between the game and the second screen ([`PadInput::Switch`]).
    Switch,
    /// Let go at once, closes the window in front ([`HardwareKey::CloseWindow`]); held, quits its
    /// program ([`HardwareKey::Quit`]).
    Close,
    /// With a game in front, the game's Guide button while both are held, which opens Steam's overlay.
    Guide,
}

/// A row of controls: inputs that do one thing between them, and what that is. A `\n` in it starts a
/// line of its own in Help, where each line fits its column.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Controls<A: 'static> {
    pub inputs: &'static [(Input, A)],
    pub says: &'static str,
}

impl<A> Controls<A> {
    /// The inputs' names: "B", "LB / RB", "R stick down" (a stick's direction is named short, to fit
    /// Help's column), and View as "View (Select)", the name it is also known by.
    pub fn label(&self, out: &mut impl Write) -> fmt::Result {
        for (i, (input, _)) in self.inputs.iter().enumerate() {
            if i > 0 {
                out.write_str(" / ")?;
            }
            match input {
                Input::StickDir(side, dir) => write!(out, "{} stick {}", if *side == Side::Left { "L" } else { "R" }, dir.name())?,
                Input::Button(Button::View) => out.write_str("View (Select)")?,
                input => input.label(out)?,
            }
        }
        Ok(())
    }
}

const fn right(dir: Dir) -> Input {
    Input::StickDir(Side::Right, dir)
}

const fn button(b: Button) -> Input {
    Input::Button(b)
}

/// Home's combinations: Home held, then the input. The game sees neither; any other button pressed with
/// Home is Home's too and does nothing.
pub const HOME_CHORDS: [Controls<HomeAction>; 10] = [
    Controls { inputs: &[(button(Button::B), HomeAction::Close)], says: "close the window;\nheld, quit it" },
    Controls {
        inputs: &[(button(Button::View), HomeAction::Switch)],
        says: "the pad to the second screen\nand back; there it types while\nthe keyboard tab is open",
    },
    Controls { inputs: &[(right(Dir::Down), HomeAction::Key(HardwareKey::WindowDown))], says: "the window down to the\nsecond screen" },
    Controls { inputs: &[(right(Dir::Up), HomeAction::Key(HardwareKey::WindowUp))], says: "the window back up" },
    Controls { inputs: &[(right(Dir::Left), HomeAction::Key(HardwareKey::WindowPrevious))], says: "the program's previous\nwindow" },
    Controls { inputs: &[(right(Dir::Right), HomeAction::Key(HardwareKey::WindowNext))], says: "the program's next window" },
    Controls { inputs: &[(button(Button::RS), HomeAction::Key(HardwareKey::BottomView))], says: "the windows moved to the\nsecond screen, or its tabs" },
    Controls { inputs: &[(button(Button::Menu), HomeAction::Key(HardwareKey::BottomPower))], says: "the second screen off or on" },
    Controls { inputs: &[(button(Button::RB), HomeAction::Key(HardwareKey::Screenshot))], says: "a screenshot of both screens" },
    Controls { inputs: &[(button(Button::Back), HomeAction::Guide)], says: "the game's Guide button,\nfor Steam's overlay" },
];

/// What the pad's buttons do on ClamShell's screens ([`crate::PadRoute::Ui`]). The D-pad and the left
/// stick move the focus.
pub const PAD: [Controls<PadInput>; 6] = [
    Controls { inputs: &[(button(Button::A), PadInput::A(true))], says: "press; held, its menu" },
    Controls { inputs: &[(button(Button::B), PadInput::B), (button(Button::Back), PadInput::Back)], says: "back" },
    Controls {
        inputs: &[(button(Button::Y), PadInput::Y), (button(Button::X), PadInput::X), (button(Button::Menu), PadInput::Start)],
        says: "as their badges say",
    },
    Controls {
        inputs: &[(button(Button::LB), PadInput::Shoulder(-1)), (button(Button::RB), PadInput::Shoulder(1))],
        says: "a page, or the tab before\nor after",
    },
    Controls {
        inputs: &[(Input::Trigger(Side::Left), PadInput::Trigger(-1)), (Input::Trigger(Side::Right), PadInput::Trigger(1))],
        says: "the first or the last",
    },
    Controls { inputs: &[(button(Button::View), PadInput::Switch)], says: "the other screen" },
];

/// What `input` does held with Home, if it is one of [`HOME_CHORDS`].
pub fn home_chord(input: Input) -> Option<HomeAction> {
    find(&HOME_CHORDS, input)
}

/// What `input` does on ClamShell's screens, if it is one of [`PAD`]. A's is [`PadInput::A`] pressed.
pub fn pad_input(input: Input) -> Option<PadInput> {
    find(&PAD, input)
}

fn find<A: Copy>(rows: &[Controls<A>], input: Input) -> Option<A> {
    rows.iter().flat_map(|row| row.inputs).find(|(i, _)| *i == input).map(|(_, a)| *a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_named_by_their_inputs() {
        fn label<A>(row: &Controls<A>) -> Result<String, fmt::Error> {
            let mut s = String::new();
            row.label(&mut s).map(|()| s)
        }
        assert_eq!(label(&HOME_CHORDS[0]).as_deref(), Ok("B"));
        assert_eq!(label(&HOME_CHORDS[1]).as_deref(), Ok("View (Select)"));
        assert_eq!(label(&HOME_CHORDS[2]).as_deref(), Ok("R stick down"));
        assert_eq!(label(&PAD[3]).as_deref(), Ok("LB / RB"));
        assert_eq!(label(&PAD[4]).as_deref(), Ok("LT / RT"));
    }

    #[test]
    fn an_input_is_in_a_table_once() {
        for rows in [
            HOME_CHORDS.iter().flat_map(|r| r.inputs.iter().map(|(i, _)| *i)).collect::<Vec<_>>(),
            PAD.iter().flat_map(|r| r.inputs.iter().map(|(i, _)| *i)).collect(),
        ] {
            for (n, input) in rows.iter().enumerate() {
                assert!(!rows.iter().take(n).any(|i| i == input), "{input:?} twice");
            }
        }
    }
}
