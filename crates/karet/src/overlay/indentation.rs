//! The Select Indentation picker: one row per way to indent a document, each
//! running the command of the same name.

use karet_session::Indentation;

use super::Overlay;
use super::OverlayEvent;
use super::Picker;
use super::PickerKind;
use crate::command::Command;

/// Every row, in display order: the space widths, tabs, then detection.
const ROWS: [Command; 10] = [
    Command::IndentWithSpaces(1),
    Command::IndentWithSpaces(2),
    Command::IndentWithSpaces(3),
    Command::IndentWithSpaces(4),
    Command::IndentWithSpaces(5),
    Command::IndentWithSpaces(6),
    Command::IndentWithSpaces(7),
    Command::IndentWithSpaces(8),
    Command::IndentWithTabs,
    Command::DetectIndentation,
];

impl Overlay {
    /// The Select Indentation picker, with the row for `current` highlighted.
    #[must_use]
    pub(crate) fn indentation(current: Indentation) -> Self {
        let row = ROWS.iter().position(|command| match (command, current) {
            (Command::IndentWithSpaces(size), Indentation::Spaces(now)) => u16::from(*size) == now,
            (Command::IndentWithTabs, Indentation::Tabs) => true,
            _ => false,
        });
        let items = ROWS
            .into_iter()
            .map(|command| {
                (
                    command.label().to_owned(),
                    OverlayEvent::AcceptCommand(command),
                )
            })
            .collect();
        let mut picker = Picker::new("Select Indentation", items);
        for _ in 0..row.unwrap_or_default() {
            picker.select_down();
        }
        Self::picker(PickerKind::Commands, picker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn highlighted(current: Indentation) -> Option<Command> {
        match Overlay::indentation(current).accept() {
            OverlayEvent::AcceptCommand(command) => Some(command),
            _ => None,
        }
    }

    #[test]
    fn the_indentation_in_effect_is_highlighted() {
        for (current, row) in [
            (Indentation::Spaces(1), Command::IndentWithSpaces(1)),
            (Indentation::Spaces(4), Command::IndentWithSpaces(4)),
            (Indentation::Tabs, Command::IndentWithTabs),
            // A width with no row of its own starts at the top.
            (Indentation::Spaces(12), Command::IndentWithSpaces(1)),
        ] {
            assert_eq!(highlighted(current), Some(row), "{current:?}");
        }
    }
}
