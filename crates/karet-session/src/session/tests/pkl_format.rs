    // ---- Pkl, formatted by the `pkl` the user installed.
    //
    // The program is run as `PROGRAM format -` in the document's directory, so
    // `sh` with a script named `format` there stands in for it without ever
    // executing a file a parallel test's fork may still hold open for writing.

    /// The program for a `pkl` that is not installed.
    const NO_PKL: &str = "karet-test-no-such-pkl";

    /// Collapses runs of spaces, and exits as `pkl format` does after changing
    /// something.
    #[cfg(unix)]
    const COLLAPSE_SPACES: &str = "sed 's/  */ /g'\nexit 11\n";

    /// An open Pkl document whose formatter is a script, and what the session
    /// needs driving with.
    struct PklFixture {
        dir: tempfile::TempDir,
        path: PathBuf,
        session: Session,
        doc: DocumentId,
        events: EventRx,
        updates: mpsc::UnboundedReceiver<LspUpdate>,
    }

    impl PklFixture {
        /// Open `text` as a Pkl file, formatted by `program`.
        fn open(text: &str, program: &str) -> Result<Self, Box<dyn std::error::Error>> {
            let dir = tempfile::tempdir()?;
            let path = dir.path().join("config.pkl");
            std::fs::write(&path, text)?;
            let (mut session, doc, events) =
                format_on_save_session(&path).ok_or("the document never opened")?;
            session.pkl_formatter.program = program.into();
            let updates = session.take_lsp_updates().ok_or("the updates were taken")?;
            Ok(Self { dir, path, session, doc, events, updates })
        }

        /// Open `text` as a Pkl file, formatted by a shell `script`.
        #[cfg(unix)]
        fn scripted(text: &str, script: &str) -> Result<Self, Box<dyn std::error::Error>> {
            let fixture = Self::open(text, "sh")?;
            std::fs::write(fixture.dir.path().join("format"), script)?;
            Ok(fixture)
        }

        fn save(&mut self, request: u64) {
            self.session.handle(RequestId(request), DocumentCommand::Save {
                doc: self.doc,
                cause: SaveCause::Manual,
            });
        }

        fn format(&mut self, request: u64, scope: crate::api::FormatScope) {
            let request_body = crate::api::FormatRequest { doc: self.doc, scope };
            self.session.handle(
                RequestId(request),
                crate::api::LspCommand::Format(request_body),
            );
        }

        /// Hand the session the formatter's answer, once it arrives.
        fn answer(&mut self) -> TestResult {
            loop {
                let update = self.updates.blocking_recv().ok_or("no answer came")?;
                let done = matches!(update, LspUpdate::Formatting { .. });
                self.session.apply_lsp_update(update);
                if done {
                    return Ok(());
                }
            }
        }

        fn on_disk(&self) -> String {
            std::fs::read_to_string(&self.path).unwrap_or_default()
        }

        fn buffer(&self) -> String {
            self.session.document(self.doc).map(|doc| doc.buffer().text()).unwrap_or_default()
        }

        /// Every formatting notice so far, with the request it answers.
        fn notices(&mut self) -> Vec<(Option<RequestId>, String)> {
            let mut found = Vec::new();
            while let Some((id, event)) = self.events.try_recv() {
                if let Event::Notification { message, .. } = event
                    && message.starts_with("format")
                {
                    found.push((id, message));
                }
            }
            found
        }
    }

    /// The last line is unterminated and holds a character two UTF-16 units
    /// wide, so an end computed in the wrong columns leaves some of it behind.
    #[cfg(unix)]
    #[test]
    fn a_pkl_save_waits_for_the_formatter_and_writes_its_output() -> TestResult {
        let messy = "a   =   1\nb   =   \"𝒳𝒳\"";
        let mut pkl = PklFixture::scripted(messy, COLLAPSE_SPACES)?;

        pkl.save(2);
        assert!(!saved(&mut pkl.events), "the save waits for the formatter");
        assert_eq!(pkl.on_disk(), messy);

        pkl.answer()?;
        assert!(saved(&mut pkl.events));
        assert_eq!(pkl.on_disk(), "a = 1\nb = \"𝒳𝒳\"\n");
        assert!(pkl.session.pending_format_saves.is_empty());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn formatted_pkl_is_left_as_it_is() -> TestResult {
        let mut pkl = PklFixture::scripted("a = 1\n", "cat\n")?;
        let version = pkl.session.document(pkl.doc).map(|doc| doc.version());

        pkl.format(2, crate::api::FormatScope::Document);
        pkl.answer()?;

        assert_eq!(pkl.session.document(pkl.doc).map(|doc| doc.version()), version);
        assert_eq!(pkl.notices(), Vec::new());
        Ok(())
    }

    /// Pkl 0.30.0 and 0.30.1 print a newline after the text, whether or not
    /// they changed anything. It never reaches the document.
    #[cfg(unix)]
    #[test]
    fn the_extra_newline_of_early_pkl_versions_is_dropped() -> TestResult {
        for (text, script) in [
            ("a = 1\n", "cat\necho\n"),
            ("a   =   1\n", "sed 's/  */ /g'\necho\nexit 11\n"),
        ] {
            let mut pkl = PklFixture::scripted(text, script)?;
            pkl.save(2);
            pkl.answer()?;
            assert!(saved(&mut pkl.events), "{text:?}");
            assert_eq!(pkl.on_disk(), "a = 1\n", "{text:?}");
        }
        Ok(())
    }

    /// `"[pkl]": { "formatOnSave": false }` keeps a save from starting `pkl`:
    /// the save is written at once, and nothing waits for an answer.
    #[cfg(unix)]
    #[test]
    fn a_pkl_override_turns_the_formatter_off_for_saves() -> TestResult {
        let messy = "a   =   1\n";
        let mut pkl = PklFixture::scripted(messy, COLLAPSE_SPACES)?;
        let selector = LanguageSelector::from_language("pkl").ok_or("no pkl selector")?;
        pkl.session.adopt_settings(|settings| {
            settings.editor.language_overrides.insert(
                selector,
                EditorOverride {
                    format_on_save: Some(false),
                    ..EditorOverride::default()
                },
            );
        });

        pkl.save(2);
        assert!(saved(&mut pkl.events), "the save waits for nothing");
        assert!(pkl.session.pending_format_saves.is_empty());
        assert_eq!(pkl.on_disk(), messy);

        // Formatting by hand still works.
        pkl.format(3, crate::api::FormatScope::Document);
        pkl.answer()?;
        assert_eq!(pkl.buffer(), "a = 1\n");
        Ok(())
    }

    /// Without `pkl` every save still lands. The first says why nothing was
    /// formatted, tagged with no request because the write answers that; the
    /// rest are quiet. A format asked for by hand always says so.
    #[test]
    fn a_missing_pkl_is_reported_once_for_saves_and_always_by_hand() -> TestResult {
        let messy = "a   =   1\n";
        let mut pkl = PklFixture::open(messy, NO_PKL)?;

        pkl.save(2);
        pkl.answer()?;
        assert_eq!(pkl.on_disk(), messy);
        assert!(pkl.session.pending_format_saves.is_empty());
        let notices = pkl.notices();
        assert!(
            matches!(&notices[..], [(None, message)] if message.contains("`pkl` is not installed")),
            "{notices:?}"
        );

        pkl.save(3);
        pkl.answer()?;
        assert_eq!(pkl.notices(), Vec::new());

        pkl.format(4, crate::api::FormatScope::Document);
        pkl.answer()?;
        let notices = pkl.notices();
        assert!(
            matches!(&notices[..], [(Some(RequestId(4)), message)]
                if message.contains("`pkl` is not installed")),
            "{notices:?}"
        );
        Ok(())
    }

    /// `pkl format` refuses a file it cannot parse. A save goes ahead in
    /// silence; a format asked for by hand quotes the reason.
    #[cfg(unix)]
    #[test]
    fn a_pkl_that_does_not_parse_is_saved_as_typed() -> TestResult {
        let refuse = "echo half\necho 'Unexpected token' >&2\necho 'more' >&2\nexit 1\n";
        let mut pkl = PklFixture::scripted("a = = 1\n", refuse)?;

        pkl.save(2);
        pkl.answer()?;
        assert_eq!(pkl.on_disk(), "a = = 1\n");
        assert_eq!(pkl.notices(), Vec::new());

        pkl.format(3, crate::api::FormatScope::Document);
        pkl.answer()?;
        assert_eq!(pkl.buffer(), "a = = 1\n");
        assert_eq!(
            pkl.notices(),
            vec![(
                Some(RequestId(3)),
                "format: `pkl format` failed: Unexpected token".to_owned()
            )]
        );
        Ok(())
    }

    /// A program that reports success and prints nothing must not empty the
    /// document.
    #[cfg(unix)]
    #[test]
    fn an_empty_answer_from_pkl_never_empties_the_document() -> TestResult {
        let mut pkl = PklFixture::scripted("a = 1\n", "exit 0\n")?;
        pkl.format(2, crate::api::FormatScope::Document);
        pkl.answer()?;
        assert_eq!(pkl.buffer(), "a = 1\n");
        let notices = pkl.notices();
        assert!(
            matches!(&notices[..], [(_, message)] if message.contains("printed nothing")),
            "{notices:?}"
        );
        Ok(())
    }

    /// The program is killed at `editor.formatOnSaveTimeout`; the script would
    /// otherwise outlast any test run.
    #[cfg(unix)]
    #[test]
    fn a_stalled_pkl_is_stopped_at_the_format_timeout() -> TestResult {
        let mut pkl = PklFixture::scripted("a = 1\n", "exec sleep 600\n")?;
        pkl.session
            .adopt_settings(|settings| settings.editor.format_on_save_timeout = 50);
        pkl.format(2, crate::api::FormatScope::Document);
        pkl.answer()?;
        let notices = pkl.notices();
        assert!(
            matches!(&notices[..], [(_, message)] if message.contains("within 50 ms")),
            "{notices:?}"
        );
        Ok(())
    }

    /// `pkl format` only takes whole documents, so a selection is refused
    /// rather than widened to the file.
    #[test]
    fn a_pkl_selection_is_not_formatted() -> TestResult {
        let mut pkl = PklFixture::open("a   =   1\n", NO_PKL)?;
        let line = Range::new(LineCol::new(0, 0), LineCol::new(0, 3));
        pkl.format(2, crate::api::FormatScope::Ranges(vec![line]));
        assert_eq!(
            pkl.notices(),
            vec![(
                Some(RequestId(2)),
                crate::session::lsp_requests::NO_RANGE_FORMATTER.to_owned()
            )]
        );
        Ok(())
    }

    /// A Pkl language server that does not format, or that only had will-save
    /// edits to make, leaves the formatting to `pkl`, with the save still
    /// waiting.
    #[cfg(unix)]
    #[test]
    fn a_server_that_does_not_format_hands_pkl_to_the_program() -> TestResult {
        for will_save in [false, true] {
            let mut pkl = PklFixture::scripted("a   =   1\n", COLLAPSE_SPACES)?;
            let request = RequestId(3);
            pkl.session.pending_format_saves.insert(
                request,
                crate::session::PendingFormatSave {
                    doc: pkl.doc,
                    issued_ms: 0,
                },
            );
            let update = if will_save {
                will_save_answer((request, pkl.doc, 0), 0, true)
            } else {
                LspUpdate::Formatting {
                    generation: 0,
                    request,
                    doc: pkl.doc,
                    version: 0,
                    formatted: false,
                    edits: Vec::new(),
                    scope: crate::lsp::FormattingScope::Save,
                }
            };
            pkl.session.apply_lsp_update(update);
            assert!(!saved(&mut pkl.events), "will-save: {will_save}");

            pkl.answer()?;
            assert!(saved(&mut pkl.events), "will-save: {will_save}");
            let expected = if will_save { "// saved\na = 1\n" } else { "a = 1\n" };
            assert_eq!(pkl.on_disk(), expected);
        }
        Ok(())
    }
