    // Live reload through `handle_fs_event`: a change to a watched settings layer or
    // an `.editorconfig` re-resolves open documents' settings. A settings layer is
    // configuration, not workspace content, so it raises no `FsChanged`.

    /// Open `path` in `session`, returning its document once `Opened` arrives.
    fn open_for_reload(session: &mut Session, events: &mut EventRx, path: &Path) -> Option<DocumentId> {
        session.handle(
            RequestId(1),
            DocumentCommand::Open {
                path: path.to_path_buf(),
                language: None,
            },
        );
        let mut found = None;
        while let Some((_, event)) = events.try_recv() {
            if let Event::Opened { doc, .. } = event {
                found = Some(doc);
            }
        }
        found
    }

    /// Every event the session emitted since the last drain.
    fn drain_events(events: &mut EventRx) -> Vec<Event> {
        std::iter::from_fn(|| events.try_recv().map(|(_, event)| event)).collect()
    }

    /// The settings the last `DocumentSettingsChanged` for `doc` carried.
    fn settings_change(events: &[Event], doc: DocumentId) -> Option<crate::api::DocumentSettings> {
        events.iter().rev().find_map(|event| match event {
            Event::DocumentSettingsChanged { doc: changed, settings } if *changed == doc => Some(*settings),
            _ => None,
        })
    }

    #[test]
    fn a_settings_layer_change_reresolves_documents_without_fs_changed() -> TestResult {
        let dir = tempfile::tempdir()?;
        let settings_path = dir.path().join("setting.jsonc");
        let file = dir.path().join("a.txt");
        std::fs::write(&settings_path, r#"{ "editor": { "tabSize": 4 } }"#)?;
        std::fs::write(&file, "x\n")?;
        let loaded = crate::config::load::load_layer_reports(crate::config::load::ordered_layers(
            None,
            None,
            Some(settings_path.clone()),
        ));
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            loaded_config: loaded,
            ..SessionConfig::default()
        });
        let doc = open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;
        drain_events(&mut events);

        std::fs::write(&settings_path, r#"{ "editor": { "tabSize": 2 } }"#)?;
        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Modified,
            paths: vec![settings_path],
        });

        let emitted = drain_events(&mut events);
        let settings = settings_change(&emitted, doc);
        assert_eq!(settings.map(|s| s.tab_width), Some(2), "{emitted:?}");
        assert!(
            emitted.iter().any(|event| matches!(event, Event::ConfigChanged { .. })),
            "the new report must reach the client"
        );
        assert!(
            !emitted.iter().any(|event| matches!(event, Event::FsChanged { .. })),
            "a settings layer is not workspace content: {emitted:?}"
        );
        Ok(())
    }

    #[test]
    fn an_unchanged_settings_layer_rewrite_emits_nothing_for_documents() -> TestResult {
        let dir = tempfile::tempdir()?;
        let settings_path = dir.path().join("setting.jsonc");
        let file = dir.path().join("a.txt");
        let body = r#"{ "editor": { "tabSize": 3 } }"#;
        std::fs::write(&settings_path, body)?;
        std::fs::write(&file, "x\n")?;
        let loaded = crate::config::load::load_layer_reports(crate::config::load::ordered_layers(
            None,
            None,
            Some(settings_path.clone()),
        ));
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            loaded_config: loaded,
            ..SessionConfig::default()
        });
        open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;
        drain_events(&mut events);

        // A save that rewrites identical content changes nothing observable.
        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Modified,
            paths: vec![settings_path],
        });
        let emitted = drain_events(&mut events);
        assert!(
            !emitted.iter().any(|event| matches!(
                event,
                Event::ConfigChanged { .. } | Event::DocumentSettingsChanged { .. } | Event::FsChanged { .. }
            )),
            "{emitted:?}"
        );
        Ok(())
    }

    #[test]
    fn an_editorconfig_change_reresolves_open_documents() -> TestResult {
        let dir = tempfile::tempdir()?;
        let editorconfig = dir.path().join(".editorconfig");
        let file = dir.path().join("a.txt");
        std::fs::write(&editorconfig, "root = true\n")?;
        std::fs::write(&file, "x\n")?;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig::default());
        let doc = open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;
        drain_events(&mut events);

        std::fs::write(&editorconfig, "root = true\n\n[*]\nindent_style = tab\ntab_width = 3\n")?;
        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Modified,
            paths: vec![editorconfig],
        });

        let emitted = drain_events(&mut events);
        let settings = settings_change(&emitted, doc);
        assert_eq!(
            settings.map(|s| (s.insert_spaces, s.tab_width)),
            Some((false, 3)),
            "{emitted:?}"
        );
        Ok(())
    }

    /// An EditorConfig edit reaches an open document's other settings, but not
    /// the indentation the file showed when it opened (#855).
    #[test]
    fn an_editorconfig_change_leaves_the_files_own_indentation() -> TestResult {
        let dir = tempfile::tempdir()?;
        let editorconfig = dir.path().join(".editorconfig");
        let file = dir.path().join("a.txt");
        std::fs::write(&editorconfig, "root = true\n")?;
        std::fs::write(&file, "f {\n  g\n}\n")?;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig::default());
        let doc = open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;
        drain_events(&mut events);

        std::fs::write(
            &editorconfig,
            "root = true\n\n[*]\nindent_size = 8\ninsert_final_newline = false\n",
        )?;
        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Modified,
            paths: vec![editorconfig],
        });

        let emitted = drain_events(&mut events);
        let settings = settings_change(&emitted, doc);
        assert_eq!(
            settings.map(|s| (s.indentation(), s.insert_final_newline)),
            Some((crate::api::Indentation::Spaces(2), false)),
            "{emitted:?}"
        );
        Ok(())
    }

    /// The paths of every `KeymapChanged` in `events`, in order.
    fn keymap_changes(events: &[Event]) -> Vec<Vec<PathBuf>> {
        events
            .iter()
            .filter_map(|event| match event {
                Event::KeymapChanged { paths } => Some(paths.clone()),
                _ => None,
            })
            .collect()
    }

    /// Keymap paths alone start the config watch: with no roots and no settings
    /// layers, a session given only keymap files still watches them. Falsified
    /// by not adding `keymap_paths` to the watched paths in `Session::new`.
    #[test]
    fn keymap_paths_alone_start_the_watch() -> TestResult {
        let dir = tempfile::tempdir()?;
        let (unwatched, _events, _snaps) = Session::new(SessionConfig::default());
        assert!(unwatched.watcher.is_none(), "nothing to watch, so no watcher");
        let (watched, _events, _snaps) = Session::new(SessionConfig {
            keymap_paths: vec![dir.path().join("keymap.jsonc")],
            ..SessionConfig::default()
        });
        assert!(watched.watcher.is_some(), "the keymap file must be watched");
        Ok(())
    }

    /// The user's keymap lives outside every root: its change reaches the client
    /// as `KeymapChanged` and, being configuration, raises no `FsChanged`.
    /// Falsified by dropping the keymap filter in `handle_fs_event`.
    #[test]
    fn a_user_keymap_change_emits_keymap_changed_without_fs_changed() -> TestResult {
        let root = tempfile::tempdir()?;
        let user = tempfile::tempdir()?;
        let keymap = user.path().join("keymap.jsonc");
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            roots: vec![root.path().to_path_buf()],
            keymap_paths: vec![keymap.clone()],
            ..SessionConfig::default()
        });
        drain_events(&mut events);

        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Created,
            paths: vec![keymap.clone()],
        });

        let emitted = drain_events(&mut events);
        assert_eq!(keymap_changes(&emitted), vec![vec![keymap]], "{emitted:?}");
        assert!(
            !emitted.iter().any(|event| matches!(event, Event::FsChanged { .. })),
            "a keymap outside every root is not workspace content: {emitted:?}"
        );
        Ok(())
    }

    /// The project's keymap sits inside the root, so it is both configuration
    /// (`KeymapChanged`) and workspace content (`FsChanged`, for search and
    /// status), and only the keymap path is named in `KeymapChanged`.
    #[test]
    fn a_project_keymap_change_is_also_workspace_content() -> TestResult {
        let root = tempfile::tempdir()?;
        let keymap = root.path().join(".karet").join("keymap.jsonc");
        let other = root.path().join("a.txt");
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            roots: vec![root.path().to_path_buf()],
            keymap_paths: vec![keymap.clone()],
            ..SessionConfig::default()
        });
        drain_events(&mut events);

        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Modified,
            paths: vec![keymap.clone(), other.clone()],
        });

        let emitted = drain_events(&mut events);
        assert_eq!(keymap_changes(&emitted), vec![vec![keymap.clone()]], "{emitted:?}");
        let fs_changed = emitted.iter().find_map(|event| match event {
            Event::FsChanged { paths } => Some(paths.clone()),
            _ => None,
        });
        assert_eq!(fs_changed, Some(vec![keymap, other]), "{emitted:?}");
        Ok(())
    }

    /// A workspace change that touches no keymap file emits no `KeymapChanged`,
    /// so an ordinary save never costs the client a keymap reload.
    #[test]
    fn a_non_keymap_change_emits_no_keymap_changed() -> TestResult {
        let root = tempfile::tempdir()?;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            roots: vec![root.path().to_path_buf()],
            keymap_paths: vec![root.path().join(".karet").join("keymap.jsonc")],
            ..SessionConfig::default()
        });
        drain_events(&mut events);

        session.handle_fs_event(karet_watch::FsEvent {
            kind: karet_watch::FsEventKind::Modified,
            paths: vec![root.path().join("keymap.jsonc")],
        });

        let emitted = drain_events(&mut events);
        assert!(keymap_changes(&emitted).is_empty(), "{emitted:?}");
        Ok(())
    }

    #[test]
    fn files_encoding_decides_the_byte_order_mark_on_save() -> TestResult {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join(".editorconfig"), "root = true\n")?;
        let file = dir.path().join("a.txt");
        std::fs::write(&file, "\u{feff}x\n")?;
        let mut settings = crate::config::Settings::default();
        settings.files.encoding = crate::config::schema::Encoding::Utf8;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            loaded_config: crate::config::LoadedConfig::from_settings(settings),
            ..SessionConfig::default()
        });
        let doc = open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;

        session.handle(
            RequestId(2),
            DocumentCommand::Save {
                doc,
                cause: SaveCause::Manual,
            },
        );

        assert_eq!(std::fs::read(&file)?, b"x\n", "`utf-8` drops the file's BOM");
        Ok(())
    }

    /// A `Cargo.lock` document resolves its settings under the `[toml]` override,
    /// the selector its file type carries, not its display name. Falsified by
    /// resolving the document's settings against `"Cargo lockfile"` (#617).
    #[test]
    fn a_cargo_lock_document_takes_the_toml_override() -> TestResult {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join(".editorconfig"), "root = true\n")?;
        let file = dir.path().join("Cargo.lock");
        std::fs::write(&file, "version = 4\n")?;
        let mut settings = crate::config::Settings::default();
        settings.editor.tab_size = 4;
        let selector = crate::config::schema::LanguageSelector::from_language("toml")
            .ok_or("no toml selector")?;
        settings.editor.language_overrides.insert(
            selector,
            crate::config::schema::EditorOverride {
                tab_size: Some(2),
                ..crate::config::schema::EditorOverride::default()
            },
        );
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            loaded_config: crate::config::LoadedConfig::from_settings(settings),
            ..SessionConfig::default()
        });
        let doc = open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;
        let doc = session.store.docs.get(&doc).ok_or("opened document not stored")?;
        assert_eq!(doc.file_type.name(), "Cargo lockfile");
        assert_eq!(doc.language_selector, Some("toml"));
        assert_eq!(doc.settings.indent_size, 2);
        assert_eq!(doc.settings.tab_width, 2);
        Ok(())
    }

    /// Global `tabSize` 4 with a `[selector]` patch setting it to `tab_size`.
    fn tab_size_override(selector: &str, tab_size: u8) -> Option<crate::config::Settings> {
        let mut settings = crate::config::Settings::default();
        settings.editor.tab_size = 4;
        settings.editor.language_overrides.insert(
            crate::config::schema::LanguageSelector::from_language(selector)?,
            crate::config::schema::EditorOverride {
                tab_size: Some(tab_size),
                ..crate::config::schema::EditorOverride::default()
            },
        );
        Some(settings)
    }

    /// A rename re-types the document, so the new language's override applies to
    /// the settings and syntax work that read `file_type`. Falsified by a
    /// `retarget` that leaves the file type stale, keeping the old language's
    /// override (or none).
    #[test]
    fn a_rename_retypes_the_document_for_its_settings() -> TestResult {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join(".editorconfig"), "root = true\n")?;
        let file = dir.path().join("main.rs");
        std::fs::write(&file, "x = 1\n")?;
        let settings = tab_size_override("python", 2).ok_or("no python selector")?;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            loaded_config: crate::config::LoadedConfig::from_settings(settings),
            ..SessionConfig::default()
        });
        let doc = open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;
        let renamed = dir.path().join("main.py");
        session.handle(
            RequestId(2),
            DocumentCommand::Retarget {
                doc,
                path: renamed,
            },
        );
        let stored = session.store.docs.get(&doc).ok_or("document not stored")?;
        assert_eq!(stored.file_type.config_selector(), Some("python"));
        assert_eq!(stored.language_selector, Some("python"));
        assert_eq!(stored.settings.indent_size, 2);
        let resolved = session.config.settings().editor.for_language(Some(stored.file_type));
        assert_eq!(resolved.tab_size(), 2);
        Ok(())
    }

    /// A CBOR document recognized by content alone (the self-describe tag, no
    /// `.cbor` extension) is typed CBOR, as the client's tab is, so `[cbor]`
    /// reaches its session-side settings; a rename keeps it CBOR. Falsified by
    /// typing it from the path, which finds no language at all.
    #[cfg(feature = "cbor")]
    #[test]
    fn a_cbor_document_recognized_by_content_takes_the_cbor_override() -> TestResult {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join(".editorconfig"), "root = true\n")?;
        let file = dir.path().join("payload");
        // The self-describe tag 55799 (0xd9d9f7), then the array [1, 2].
        std::fs::write(&file, [0xd9u8, 0xd9, 0xf7, 0x82, 0x01, 0x02])?;
        let settings = tab_size_override("cbor", 2).ok_or("no cbor selector")?;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            loaded_config: crate::config::LoadedConfig::from_settings(settings),
            ..SessionConfig::default()
        });
        let doc = open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;
        let stored = session.store.docs.get(&doc).ok_or("document not stored")?;
        assert_eq!(stored.language_selector, Some("cbor"));
        assert_eq!(stored.settings.indent_size, 2);

        let renamed = dir.path().join("payload.json");
        session.handle(
            RequestId(2),
            DocumentCommand::Retarget {
                doc,
                path: renamed,
            },
        );
        let stored = session.store.docs.get(&doc).ok_or("document not stored")?;
        assert_eq!(stored.language_selector, Some("cbor"), "a rename keeps it CBOR");
        assert_eq!(stored.settings.indent_size, 2);
        Ok(())
    }

    /// A text document renamed to a `.cbor` path is still text (the session saves
    /// it as text), so it keeps the language it had, as the client's tab does.
    /// Falsified by re-typing it from the new path alone.
    #[test]
    fn a_text_document_renamed_to_cbor_keeps_its_language() -> TestResult {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("notes.toml");
        std::fs::write(&file, "a = 1\n")?;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig::default());
        let doc = open_for_reload(&mut session, &mut events, &file).ok_or("no Opened event")?;
        session.handle(
            RequestId(2),
            DocumentCommand::Retarget {
                doc,
                path: dir.path().join("notes.cbor"),
            },
        );
        let stored = session.store.docs.get(&doc).ok_or("document not stored")?;
        assert_eq!(stored.language_selector, Some("toml"));
        assert_eq!(stored.file_type.config_selector(), Some("toml"));
        Ok(())
    }

    /// The indentation and tab stop `path` opens with under `config`.
    fn opened_indentation(
        path: &Path,
        config: crate::config::LoadedConfig,
    ) -> Option<(Indentation, u16)> {
        let (mut session, mut events, _snaps) = Session::new(SessionConfig {
            loaded_config: config,
            ..SessionConfig::default()
        });
        session.handle(
            RequestId(1),
            DocumentCommand::Open {
                path: path.to_path_buf(),
                language: None,
            },
        );
        let doc = opened_doc(&mut events)?;
        let settings = session.store.docs.get(&doc)?.settings;
        Some((settings.indentation(), settings.tab_width))
    }

    /// Settings with `tabSize` 8, over which every other layer is told apart.
    fn tab_size_8() -> crate::config::LoadedConfig {
        let mut settings = crate::config::Settings::default();
        settings.editor.tab_size = 8;
        crate::config::LoadedConfig::from_settings(settings)
    }

    /// The order issue #855 asks for: the file's own indentation, then
    /// EditorConfig, then karet's settings, then the format's default.
    #[test]
    fn a_files_own_indentation_outranks_editorconfig_settings_and_the_format() -> TestResult {
        let dir = tempfile::tempdir()?;
        let editorconfig = dir.path().join(".editorconfig");
        let indented = dir.path().join("indented.toml");
        let flat = dir.path().join("flat.toml");
        let tabbed = dir.path().join("tabbed.toml");
        std::fs::write(&indented, "a = [\n    1,\n]\n")?;
        std::fs::write(&flat, "a = 1\n")?;
        std::fs::write(&tabbed, "a = [\n\t1,\n]\n")?;

        std::fs::write(&editorconfig, "root = true\n[*]\nindent_size = 3\n")?;
        let spaces = |size| Some((Indentation::Spaces(size), size));
        assert_eq!(opened_indentation(&indented, tab_size_8()), spaces(4));
        assert_eq!(opened_indentation(&flat, tab_size_8()), spaces(3));
        // A tab does not say how wide it is, so the configured stop stands.
        assert_eq!(
            opened_indentation(&tabbed, tab_size_8()),
            Some((Indentation::Tabs, 3))
        );

        std::fs::write(&editorconfig, "root = true\n")?;
        assert_eq!(opened_indentation(&flat, tab_size_8()), spaces(8));
        let unset = crate::config::LoadedConfig::default;
        assert_eq!(opened_indentation(&flat, unset()), spaces(2));
        assert_eq!(opened_indentation(&indented, unset()), spaces(4));

        // Only TOML has a default of its own.
        let text = dir.path().join("flat.txt");
        std::fs::write(&text, "a\n")?;
        assert_eq!(opened_indentation(&text, unset()), spaces(4));
        Ok(())
    }

    /// `tabSize: 4` written out is a setting like any other, though it equals
    /// the default, and so is one under the format's own selector.
    #[test]
    fn a_setting_equal_to_the_default_still_outranks_the_formats() -> TestResult {
        let dir = tempfile::tempdir()?;
        std::fs::write(dir.path().join(".editorconfig"), "root = true\n")?;
        let file = dir.path().join("a.toml");
        std::fs::write(&file, "a = 1\n")?;
        let layer = dir.path().join("setting.jsonc");
        for body in [
            r#"{ "editor": { "tabSize": 4 } }"#,
            r#"{ "editor": { "[toml]": { "tabSize": 4 } } }"#,
        ] {
            std::fs::write(&layer, body)?;
            let loaded = crate::config::load::load_layer_reports(
                crate::config::load::ordered_layers(None, None, Some(layer.clone())),
            );
            assert_eq!(
                opened_indentation(&file, loaded),
                Some((Indentation::Spaces(4), 4)),
                "{body}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_tab_stop_set_apart_from_the_indent_survives_detection() -> TestResult {
        let (dir, path) = write_temp("a.c", "f {\n  g\n}\n").ok_or("temp file not written")?;
        std::fs::write(
            dir.path().join(".editorconfig"),
            "root = true\n[*]\nindent_size = 4\ntab_width = 8\n",
        )?;
        assert_eq!(
            opened_indentation(&path, crate::config::LoadedConfig::default()),
            Some((Indentation::Spaces(2), 8))
        );
        Ok(())
    }

    /// Send `SetIndentation` as `id`, and return the settings that answer it.
    fn choose_indentation(
        session: &mut Session,
        events: &mut EventRx,
        id: u64,
        doc: DocumentId,
        indentation: Option<Indentation>,
    ) -> Option<crate::api::DocumentSettings> {
        while events.try_recv().is_some() {}
        session.handle(
            RequestId(id),
            DocumentCommand::SetIndentation { doc, indentation },
        );
        std::iter::from_fn(|| events.try_recv()).find_map(|(answered, event)| match event {
            Event::DocumentSettingsChanged { settings, .. } if answered == Some(RequestId(id)) => {
                Some(settings)
            },
            _ => None,
        })
    }

    #[test]
    fn choosing_an_indentation_keeps_the_text_and_outlasts_a_reload() -> TestResult {
        let text = "f {\n    g\n}\n";
        let (dir, path) = write_temp("a.txt", text).ok_or("temp file not written")?;
        let editorconfig = dir.path().join(".editorconfig");
        std::fs::write(&editorconfig, "root = true\n")?;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig::default());
        session.handle(
            RequestId(1),
            DocumentCommand::Open {
                path,
                language: None,
            },
        );
        let doc = opened_doc(&mut events).ok_or("no Opened event")?;

        let chosen = choose_indentation(&mut session, &mut events, 2, doc, Some(Indentation::Tabs))
            .ok_or("the choice was not answered")?;
        assert_eq!(chosen.indentation(), Indentation::Tabs);
        assert_eq!(chosen.indent_unit(), "\t");
        // Asked for what is already in effect, it is still answered.
        let again = choose_indentation(&mut session, &mut events, 3, doc, Some(Indentation::Tabs));
        assert_eq!(again, Some(chosen));
        assert!(session.document(doc).is_some_and(|view| {
            view.buffer().text() == text && !view.buffer().is_dirty()
        }));

        std::fs::write(&editorconfig, "root = true\n[*]\nindent_size = 2\n")?;
        session.refresh_document_settings(&[doc]);
        let current = session.store.docs.get(&doc).map(|doc| doc.settings.indentation());
        assert_eq!(current, Some(Indentation::Tabs));

        // Back to what the text shows.
        let detected = choose_indentation(&mut session, &mut events, 4, doc, None);
        assert_eq!(
            detected.map(crate::api::DocumentSettings::indentation),
            Some(Indentation::Spaces(4))
        );
        Ok(())
    }

    #[test]
    fn an_indentation_out_of_range_is_narrowed_and_an_unknown_document_reported() -> TestResult {
        let (_dir, path) = write_temp("a.txt", "a\n").ok_or("temp file not written")?;
        let (mut session, mut events, _snaps) = Session::new(SessionConfig::default());
        session.handle(
            RequestId(1),
            DocumentCommand::Open {
                path,
                language: None,
            },
        );
        let doc = opened_doc(&mut events).ok_or("no Opened event")?;
        for (asked, used) in [(0, 1), (u16::MAX, Indentation::MAX_SPACES)] {
            let asked = Some(Indentation::Spaces(asked));
            let answer = choose_indentation(&mut session, &mut events, 2, doc, asked);
            assert_eq!(answer.map(|settings| settings.indent_size), Some(used));
        }

        let unknown = DocumentId(404);
        assert_eq!(choose_indentation(&mut session, &mut events, 3, unknown, None), None);
        session.handle(
            RequestId(4),
            DocumentCommand::SetIndentation { doc: unknown, indentation: None },
        );
        assert!(matches!(
            events.try_recv(),
            Some((Some(RequestId(4)), Event::Notification { .. }))
        ));
        Ok(())
    }

    /// Issue #855: saving a four-space `Cargo.toml` rewrote it to two. The
    /// formatter still formats (`x=1`), at the file's own indentation, whatever
    /// EditorConfig says, and at the one chosen since.
    #[cfg(feature = "toml-format")]
    #[test]
    fn the_builtin_toml_formatter_keeps_the_files_indentation() -> TestResult {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("Cargo.toml");
        std::fs::write(
            dir.path().join(".editorconfig"),
            "root = true\n[*]\nindent_size = 2\n",
        )?;
        // The comment keeps the formatter from joining the lines.
        std::fs::write(&path, "x=1\na = [\n    # one\n    1,\n]\n")?;
        let (mut session, doc, mut events) =
            format_on_save_session(&path).ok_or("the document never opened")?;
        session.handle(RequestId(2), DocumentCommand::Save {
                doc,
                cause: SaveCause::Manual,
            });
        assert!(saved(&mut events));
        assert_eq!(
            std::fs::read_to_string(&path)?,
            "x = 1\na = [\n    # one\n    1,\n]\n"
        );

        session.handle(
            RequestId(3),
            DocumentCommand::SetIndentation {
                doc,
                indentation: Some(Indentation::Tabs),
            },
        );
        session.handle(RequestId(4), DocumentCommand::Save {
                doc,
                cause: SaveCause::Manual,
            });
        assert!(saved(&mut events));
        assert_eq!(
            std::fs::read_to_string(&path)?,
            "x = 1\na = [\n\t# one\n\t1,\n]\n"
        );
        Ok(())
    }
