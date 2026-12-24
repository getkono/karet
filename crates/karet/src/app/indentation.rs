//! How the active document is indented: the status bar's label for it, and
//! switching it. The backend resolves and owns the answer
//! ([`karet_session::DocumentSettings`]); a switch asks it for another and
//! leaves the text as it is.

use karet_core::NotificationKind;
use karet_session::DocumentCommand;
use karet_session::DocumentSettings;
use karet_session::Indentation;

use crate::app::App;
use crate::app::notifications::Report;
use crate::overlay::Overlay;

impl App {
    /// The resolved settings of the active tab's document, once it is open.
    pub(super) fn active_document_settings(&self) -> Option<DocumentSettings> {
        let doc = self.tabs.get(self.active).and_then(App::tab_doc)?;
        self.docs.settings.get(&doc).copied()
    }

    /// The status bar's indentation segment: `Spaces: 4`, or `Tab Size: 4` for
    /// hard tabs drawn that wide. `None` with no open document on screen.
    pub(crate) fn indentation_label(&self) -> Option<String> {
        let settings = self.active_document_settings()?;
        Some(match settings.indentation() {
            Indentation::Spaces(size) => format!("Spaces: {size}"),
            Indentation::Tabs => format!("Tab Size: {}", settings.tab_width),
        })
    }

    /// Open the Select Indentation picker over the active document.
    pub(super) fn open_indentation_picker(&mut self) {
        match self.active_document_settings() {
            Some(settings) => self.open_overlay(Overlay::indentation(settings.indentation())),
            None => self.refuse_indentation(),
        }
    }

    /// Indent the active document as `indentation` says from here on, or as its
    /// text already is when that is `None`.
    pub(super) fn set_indentation(&mut self, indentation: Option<Indentation>) {
        let Some(doc) = self.tabs.get(self.active).and_then(App::tab_doc) else {
            self.refuse_indentation();
            return;
        };
        self.send_command(DocumentCommand::SetIndentation { doc, indentation });
    }

    fn refuse_indentation(&mut self) {
        self.notify(
            Report::Refusal,
            NotificationKind::System,
            "open a text file to change its indentation",
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crossterm::event::KeyCode;
    use crossterm::event::KeyModifiers;
    use crossterm::event::MouseButton;
    use crossterm::event::MouseEvent;
    use crossterm::event::MouseEventKind;
    use karet_session::Command as SessionCommand;
    use karet_session::DocumentId;
    use karet_session::Event as SessionEvent;

    use super::*;
    use crate::app::tests::support::RecordingBackend;
    use crate::app::tests::support::app;
    use crate::app::tests::support::last_message;
    use crate::app::tests::support::screen;
    use crate::app::tests::support::send_key;
    use crate::app::tests::support::text_tab;
    use crate::command::Command;
    use crate::tab::TabKind;

    const DOC: DocumentId = DocumentId(7);

    /// An app showing document [`DOC`], indented with tabs four columns wide.
    fn tabbed_app() -> (App, Arc<RecordingBackend>) {
        let backend = Arc::new(RecordingBackend::new());
        let mut app = app();
        app.backend = Some(backend.clone());
        app.push_tab(text_tab("a.txt", "x\n"));
        let active = app.active;
        if let TabKind::Code { doc, .. } = &mut app.tabs[active].kind {
            *doc = Some(DOC);
        }
        report(
            &mut app,
            DocumentSettings {
                insert_spaces: false,
                ..DocumentSettings::default()
            },
        );
        (app, backend)
    }

    fn report(app: &mut App, settings: DocumentSettings) {
        app.on_backend_event(
            None,
            SessionEvent::DocumentSettingsChanged { doc: DOC, settings },
        );
    }

    /// The indentation asked for, for every request sent.
    fn asked(backend: &RecordingBackend) -> Vec<Option<Indentation>> {
        let sent = backend.sent.lock().expect("sent commands");
        sent.iter()
            .filter_map(|(_, command)| match command {
                SessionCommand::Document(DocumentCommand::SetIndentation { doc, indentation }) => {
                    assert_eq!(*doc, DOC);
                    Some(*indentation)
                },
                _ => None,
            })
            .collect()
    }

    /// The column of `label` in the status bar of a 120-column screen.
    fn status_column(app: &mut App, label: &str) -> Option<u16> {
        let rows = screen(app, 120, 12);
        let bar = &rows[11];
        let at = bar.find(label)?;
        u16::try_from(bar[..at].chars().count()).ok()
    }

    #[test]
    fn the_status_bar_names_the_indentation_and_follows_the_backend() {
        let (mut app, _backend) = tabbed_app();
        assert!(status_column(&mut app, "Tab Size: 4 \u{b7} ").is_some());
        report(
            &mut app,
            DocumentSettings {
                indent_size: 2,
                ..DocumentSettings::default()
            },
        );
        assert!(status_column(&mut app, "Spaces: 2 \u{b7} ").is_some());
    }

    #[test]
    fn a_click_on_the_label_opens_the_switcher_and_a_row_switches() {
        let (mut app, backend) = tabbed_app();
        let column = status_column(&mut app, "Tab Size: 4").expect("the label is painted");
        app.handle_status_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row: 11,
            modifiers: KeyModifiers::NONE,
        });
        assert!(app.keyboard.overlay().is_some(), "the switcher is open");
        assert!(asked(&backend).is_empty(), "opening it switches nothing");

        // The row in effect, tabs, is highlighted; one up is eight spaces.
        send_key(&mut app, KeyCode::Up, KeyModifiers::NONE);
        send_key(&mut app, KeyCode::Enter, KeyModifiers::NONE);
        assert!(app.keyboard.overlay().is_none());
        assert_eq!(asked(&backend), [Some(Indentation::Spaces(8))]);
    }

    #[test]
    fn each_command_asks_for_its_indentation() {
        let (mut app, backend) = tabbed_app();
        app.dispatch(Command::IndentWithTabs);
        app.dispatch(Command::IndentWithSpaces(3));
        app.dispatch(Command::DetectIndentation);
        assert_eq!(
            asked(&backend),
            [Some(Indentation::Tabs), Some(Indentation::Spaces(3)), None]
        );
    }

    #[test]
    fn with_no_document_there_is_no_label_and_switching_is_refused() {
        let mut app = app();
        assert_eq!(app.indentation_label(), None);
        for command in [Command::SelectIndentation, Command::DetectIndentation] {
            app.dispatch(command);
            assert!(app.keyboard.overlay().is_none());
            assert_eq!(
                last_message(&app).as_deref(),
                Some("open a text file to change its indentation"),
                "{command:?}"
            );
        }
    }
}
