//! The markdown preview painting local images end to end: layout reserves the rows,
//! the pixels arrive off-thread, and an image clicks through to its own tab.

use super::support::*;
use crate::app::*;
use crate::preview_images::tests::png;

/// An app rooted at a scratch workspace holding `readme` and `files`, with the
/// README open and its preview beside it, drawn once.
fn previewing(readme: &str, files: &[(&str, &[u8])]) -> (App, std::path::PathBuf) {
    let root = test_dir("preview-images");
    write_file(&root, "README.md", readme.as_bytes());
    for (rel, bytes) in files {
        write_file(&root, rel, bytes);
    }
    let mut app = App::new(root.clone(), Vec::new(), Vec::new(), false);
    app.open_path(&root.join("README.md"));
    fill_reserved_tabs(&mut app);
    app.last_frame.main_rect = Rect::new(0, 0, 100, 30);
    app.dispatch(Command::MarkdownPreviewSide);
    let _ = screen(&mut app, 100, 30);
    (app, root)
}

/// The wrapped lines of the active tab's in-editor preview.
fn preview_lines(app: &App) -> Vec<karet_markdown::WrappedLine> {
    app.tabs[app.active]
        .markdown_preview
        .as_ref()
        .map(|preview| preview.wrapped.lines.clone())
        .unwrap_or_default()
}

/// The chip (or loading placeholder) naming `label` in the app's icon style.
fn chip(app: &App, label: &str) -> String {
    format!(
        "{} {label}",
        karet_widgets::UiIcon::Image.glyph(app.icon_style)
    )
}

fn image_rows(app: &App) -> usize {
    preview_lines(app)
        .iter()
        .filter(|line| line.image.is_some())
        .count()
}

/// `text` without its OSC 8 hyperlink escapes, which wrap every linked cell.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("\u{1b}]") {
        out.push_str(&rest[..start]);
        rest = rest[start..]
            .find("\u{1b}\\")
            .map_or("", |end| &rest[start + end + 2..]);
    }
    out.push_str(rest);
    out
}

/// How many halfblock cells the screen shows inside the preview. (A cell may carry
/// its glyph inside an OSC 8 hyperlink, so the glyph is matched within the symbol.)
fn halfblocks(app: &mut App) -> usize {
    let rect = app.last_frame.markdown_preview_rect();
    let buffer = frame(app, 100, 30);
    let mut count = 0;
    for y in rect.y..rect.bottom() {
        for x in rect.x..rect.right() {
            if buffer[(x, y)].symbol().contains('▀') {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn a_local_image_reserves_rows_at_once_and_paints_once_decoded() {
    let (mut app, root) = previewing(
        "# Logo\n\n<p align=\"center\"><img src=\"logo.png\" alt=\"Logo\"></p>\n",
        &[("logo.png", &png(16, 64, [200, 40, 40]))],
    );
    // 16×64 px is 2 columns by 4 rows: reserved from the first frame, before decoding.
    assert_eq!(image_rows(&app), 4);
    assert_eq!(halfblocks(&mut app), 0, "no pixels until the decode lands");
    let screen_text = plain(&screen(&mut app, 100, 30).join("\n"));
    assert!(
        !screen_text.contains(&chip(&app, "Logo")),
        "no placeholder flashes before the reveal delay:\n{screen_text}"
    );

    app.preview_images.backdate_pending();
    let screen_text = plain(&screen(&mut app, 100, 30).join("\n"));
    assert!(
        screen_text.contains(&chip(&app, "Logo")),
        "a slow decode shows a muted placeholder:\n{screen_text}"
    );

    app.preview_images.settle();
    assert_eq!(
        halfblocks(&mut app),
        2 * 4,
        "every reserved cell is painted"
    );
    assert_eq!(image_rows(&app), 4, "the layout did not move");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_centered_image_paints_in_the_middle_of_the_preview() {
    let (mut app, root) = previewing(
        "<p align=\"center\"><img src=\"logo.png\"></p>\n",
        &[("logo.png", &png(16, 16, [0, 200, 0]))],
    );
    app.preview_images.settle();
    let rect = app.last_frame.markdown_preview_rect();
    let buffer = frame(&mut app, 100, 30);
    let columns: Vec<u16> = (rect.x..rect.right())
        .filter(|&x| (rect.y..rect.bottom()).any(|y| buffer[(x, y)].symbol().contains('▀')))
        .collect();
    let (Some(&first), Some(&last)) = (columns.first(), columns.last()) else {
        panic!("the image was not painted");
    };
    let left = first - rect.x;
    let right = rect.right() - 1 - last;
    assert!(left.abs_diff(right) <= 2, "left {left}, right {right}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_remote_image_is_a_chip_and_nothing_is_fetched() {
    let (app, root) = previewing("![build](https://ci.example.com/badge.svg)\n", &[]);
    assert_eq!(image_rows(&app), 0);
    assert!(
        app.preview_images.pendings().is_empty(),
        "no load was started"
    );
    let text: String = preview_lines(&app)
        .iter()
        .map(karet_markdown::WrappedLine::text)
        .collect();
    assert!(text.contains(&chip(&app, "build")), "{text}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_chip_follows_the_icon_style_and_a_style_change_rewraps_it() {
    let (mut app, root) = previewing("![build](https://ci.example.com/badge.svg)\n", &[]);
    let text = |app: &App| -> String {
        preview_lines(app)
            .iter()
            .map(karet_markdown::WrappedLine::text)
            .collect()
    };
    assert!(
        !text(&app).contains('\u{1f5bc}'),
        "no emoji glyph: {}",
        text(&app)
    );
    for style in [
        karet_filetype::IconStyle::Unicode,
        karet_filetype::IconStyle::Ascii,
        karet_filetype::IconStyle::NerdFont,
    ] {
        // A live settings reload changes the style without touching the document.
        app.icon_style = style;
        let _ = screen(&mut app, 100, 30);
        assert!(
            text(&app).contains(&chip(&app, "build")),
            "{style:?}: {}",
            text(&app)
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_image_that_fails_to_decode_turns_back_into_a_chip() {
    let mut cut = png(16, 16, [0, 0, 0]);
    cut.truncate(40);
    let (mut app, root) = previewing("![cut](cut.png)\n", &[("cut.png", &cut)]);
    assert_eq!(image_rows(&app), 1, "rows reserved from the header");
    app.preview_images.settle();
    let _ = screen(&mut app, 100, 30);
    assert_eq!(image_rows(&app), 0, "re-wrapped once the decode failed");
    let text: String = preview_lines(&app)
        .iter()
        .map(karet_markdown::WrappedLine::text)
        .collect();
    assert!(text.contains(&chip(&app, "cut")), "{text}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn ctrl_clicking_an_image_opens_it_in_its_own_tab() {
    let (mut app, root) = previewing(
        "![logo](logo.png)\n",
        &[("logo.png", &png(16, 16, [0, 0, 200]))],
    );
    app.preview_images.settle();
    let _ = screen(&mut app, 100, 30);
    let Some(hit) = app
        .last_frame
        .markdown_link_hits()
        .find(|hit| hit.target == "logo.png")
        .cloned()
    else {
        panic!("the image left no click target");
    };
    assert!(app.handle_markdown_link_mouse(MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: hit.rect.x,
        row: hit.rect.y,
        modifiers: KeyModifiers::CONTROL,
    }));
    assert_eq!(
        app.tabs[app.active]
            .path()
            .and_then(|path| path.file_name()),
        Some(std::ffi::OsStr::new("logo.png"))
    );
    // Reserved from the name; the image arrives as bytes the backend reads.
    fill_media_tabs(&mut app);
    assert!(matches!(app.tabs[app.active].kind, TabKind::Image { .. }));
    let _ = std::fs::remove_dir_all(root);
}

mod remote {
    //! The preview of a workspace on another machine: its images come from the
    //! backend, and nothing under their paths here is read.

    use karet_session::api::FileChunk;
    use karet_session::api::WorkspaceCommand;

    use super::*;
    use crate::preview_images::PreviewImages;

    const ROOT: &str = "/not/on/this/machine";
    const LOGO: &str = "/not/on/this/machine/docs/logo.png";

    /// A read the preview asked the backend for: the request, the path, and the
    /// range.
    type Read = (RequestId, PathBuf, u64, u64);

    struct Remote {
        app: App,
        backend: Arc<RecordingBackend>,
        /// How many of the backend's commands have been looked at.
        seen: usize,
        decoded: Option<tokio::sync::mpsc::UnboundedReceiver<crate::preview_images::Decoded>>,
    }

    impl Remote {
        /// A client showing the preview of `docs/README.md`, in `root`, drawn once.
        fn previewing(root: &Path, readme: &str) -> Self {
            Self::previewing_with(PreviewImages::default(), root, readme)
        }

        /// [`previewing`](Self::previewing), out of the cache `images`.
        fn previewing_with(images: PreviewImages, root: &Path, readme: &str) -> Self {
            let backend = Arc::new(RecordingBackend::new());
            let mut app = app_at(root.to_path_buf());
            app.preview_images = images;
            app.mark_workspace_remote();
            app.backend = Some(backend.clone());
            let mut tab = text_tab("README.md", readme);
            if let TabKind::Code { path, .. } = &mut tab.kind {
                *path = root.join("docs/README.md");
            }
            app.push_tab(tab);
            app.last_frame.main_rect = Rect::new(0, 0, 100, 30);
            app.dispatch(Command::MarkdownPreviewSide);
            let mut remote = Self {
                decoded: app.preview_images.take_receiver(),
                app,
                backend,
                seen: 0,
            };
            remote.draw();
            remote
        }

        /// Draw a frame, then send what it wanted, as the event loop does.
        fn draw(&mut self) {
            let _ = screen(&mut self.app, 100, 30);
            self.app.request_preview_images();
        }

        /// The image reads sent since the last look.
        fn reads(&mut self) -> Vec<Read> {
            let sent = self
                .backend
                .sent
                .lock()
                .map(|sent| sent.clone())
                .unwrap_or_default();
            let reads = sent
                .iter()
                .skip(self.seen)
                .filter_map(|(id, command)| match command {
                    SessionCommand::Workspace(WorkspaceCommand::ReadPreviewImage {
                        path,
                        offset,
                        len,
                    }) => Some((*id, path.clone(), *offset, *len)),
                    _ => None,
                })
                .collect();
            self.seen = sent.len();
            reads
        }

        fn answer(&mut self, read: &Read, result: Result<FileChunk, String>) {
            self.app.on_backend_event(
                Some(read.0),
                SessionEvent::FileBytes {
                    path: read.1.clone(),
                    result,
                },
            );
        }

        /// Answer every read out of `file`, last modified at `modified`, until the
        /// preview asks for no more. Returns the ranges it asked for.
        fn serve(&mut self, file: &[u8], modified: u64) -> Vec<(u64, u64)> {
            let mut ranges = Vec::new();
            loop {
                let reads = self.reads();
                if reads.is_empty() {
                    return ranges;
                }
                for read in reads {
                    ranges.push((read.2, read.3));
                    self.answer(&read, Ok(chunk(file, modified, read.2, read.3)));
                }
                self.draw();
            }
        }

        /// Answer the one read outstanding out of `file`, as `altered`.
        fn answer_one(&mut self, file: &[u8], altered: impl Fn(&mut FileChunk)) {
            let reads = self.reads();
            assert_eq!(reads.len(), 1);
            for read in reads {
                let mut answer = chunk(file, 1, read.2, read.3);
                altered(&mut answer);
                self.answer(&read, Ok(answer));
            }
            self.draw();
        }

        /// Wrap the preview again, long enough after the last time to check its
        /// images.
        fn rewrap(&mut self) {
            self.app.preview_images.backdate_checks();
            // Any change of what a preview is wrapped at will do.
            self.app.icon_style = match self.app.icon_style {
                karet_filetype::IconStyle::Ascii => karet_filetype::IconStyle::Unicode,
                _ => karet_filetype::IconStyle::Ascii,
            };
            self.draw();
        }

        /// Wait for the decode under way to land, and draw it.
        fn land_decode(&mut self) {
            let decoded = self.decoded.as_mut().and_then(|rx| rx.blocking_recv());
            assert!(decoded.is_some(), "a decode landed");
            if let Some(decoded) = decoded {
                self.app.preview_images.accept(decoded);
            }
            self.draw();
        }
    }

    /// The bytes of `file` a backend answers a read of `len` from `offset` with.
    fn chunk(file: &[u8], modified: u64, offset: u64, len: u64) -> FileChunk {
        let start = usize::try_from(offset)
            .unwrap_or(usize::MAX)
            .min(file.len());
        let len = usize::try_from(len).unwrap_or(usize::MAX);
        FileChunk {
            offset,
            bytes: file[start..].iter().copied().take(len).collect(),
            total_len: file.len() as u64,
            modified_nanos: Some(modified),
        }
    }

    #[test]
    fn an_image_is_drawn_from_the_backends_bytes() {
        let mut remote = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        assert_eq!(image_rows(&remote.app), 0, "a chip until its size is known");
        assert_eq!(halfblocks(&mut remote.app), 0);

        // The path as written, resolved beside the document.
        let reads = remote.reads();
        assert_eq!(
            reads
                .iter()
                .map(|read| read.1.as_path())
                .collect::<Vec<_>>(),
            [Path::new(LOGO)]
        );
        let file = png(16, 64, [200, 40, 40]);
        for read in &reads {
            remote.answer(read, Ok(chunk(&file, 1, read.2, read.3)));
        }
        remote.draw();
        assert_eq!(image_rows(&remote.app), 4, "sized from its header");
        assert!(
            remote.reads().is_empty(),
            "the header's read already brought the whole file"
        );

        remote.land_decode();
        assert_eq!(halfblocks(&mut remote.app), 2 * 4);
    }

    /// Past the header an image is fetched only once painted, a chunk at a time.
    #[test]
    fn a_large_image_arrives_in_chunks_once_it_is_on_screen() {
        let file = png(640, 640, [10, 20, 30]);
        let megabyte = 1024 * 1024;
        assert!(file.len() as u64 > megabyte + 64 * 1024);
        let below = format!("{}![logo](logo.png)\n", "text\n\n".repeat(60));
        let mut hidden = Remote::previewing(Path::new(ROOT), &below);
        assert_eq!(hidden.serve(&file, 1), [(0, 64 * 1024)], "only its header");

        let mut remote = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        assert_eq!(
            remote.serve(&file, 1),
            [
                (0, 64 * 1024),
                (64 * 1024, megabyte),
                (64 * 1024 + megabyte, megabyte),
            ]
        );
        remote.land_decode();
        assert!(halfblocks(&mut remote.app) > 0);
    }

    /// The other machine alone knows where a path leads, so even one that looks to
    /// be outside is its to refuse, and a refusal is final until the next check.
    #[test]
    fn an_image_the_backend_refuses_stays_a_chip() {
        let mut remote = Remote::previewing(Path::new(ROOT), "![out](../../secret.png)\n");
        let reads = remote.reads();
        assert_eq!(
            reads
                .iter()
                .map(|read| read.1.as_path())
                .collect::<Vec<_>>(),
            [Path::new("/not/on/this/secret.png")]
        );
        for read in &reads {
            remote.answer(read, Err("outside the workspace".to_owned()));
        }
        remote.draw();

        assert_eq!(image_rows(&remote.app), 0);
        assert!(remote.reads().is_empty(), "not asked again at once");
        assert_eq!(last_message(&remote.app), None);
    }

    #[test]
    fn a_target_that_is_no_relative_file_is_never_asked_for() {
        let readme = "![a](https://example.com/a.png)\n\n![b](/etc/b.png)\n";
        let mut remote = Remote::previewing(Path::new(ROOT), readme);
        assert!(remote.reads().is_empty());
    }

    /// The limits are the backend's to enforce, but no answer is trusted to pass them.
    #[test]
    fn an_answer_over_the_size_guard_is_dropped() {
        let mut remote = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        let file = png(16, 16, [0, 0, 0]);
        for read in remote.reads() {
            let mut huge = chunk(&file, 1, read.2, read.3);
            huge.total_len = karet_filetype::SIZE_GUARD + 1;
            remote.answer(&read, Ok(huge));
        }
        remote.draw();
        assert_eq!(image_rows(&remote.app), 0);
        assert!(remote.reads().is_empty());
    }

    /// An image here, at the very path, is another file.
    #[test]
    fn this_machines_disk_is_not_read() -> std::io::Result<()> {
        let dir = tempfile::tempdir()?;
        std::fs::create_dir(dir.path().join("docs"))?;
        std::fs::write(dir.path().join("docs/logo.png"), png(16, 64, [1, 2, 3]))?;

        let mut remote = Remote::previewing(dir.path(), "![logo](logo.png)\n");
        assert_eq!(image_rows(&remote.app), 0);
        for read in remote.reads() {
            remote.answer(&read, Err("no such file".to_owned()));
        }
        remote.draw();

        assert_eq!(image_rows(&remote.app), 0);
        Ok(())
    }

    /// Re-wrapping asks whether the file changed without reading it again, and only
    /// one that did is.
    #[test]
    fn a_changed_image_is_read_again() {
        let mut remote = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        let old = png(16, 64, [1, 2, 3]);
        let _ = remote.serve(&old, 1);
        remote.land_decode();

        remote.rewrap();
        assert_eq!(remote.serve(&old, 1), [(0, 0)], "unchanged: a check alone");
        assert_eq!(halfblocks(&mut remote.app), 2 * 4, "and still on screen");

        remote.rewrap();
        let new = png(16, 32, [4, 5, 6]);
        assert_eq!(remote.serve(&new, 2), [(0, 0), (0, 64 * 1024)]);
        assert_eq!(image_rows(&remote.app), 2, "sized afresh");
    }

    /// A file rewritten between two chunks is started over, never joined.
    #[test]
    fn chunks_of_two_versions_are_never_joined() {
        let mut remote = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        let file = png(640, 640, [10, 20, 30]);
        for read in remote.reads() {
            remote.answer(&read, Ok(chunk(&file, 1, read.2, read.3)));
        }
        remote.draw();

        // The body is asked for; by now the file has been written again.
        assert_eq!(
            remote.serve(&file, 2),
            [
                (64 * 1024, 1024 * 1024),
                (0, 64 * 1024),
                (64 * 1024, 1024 * 1024),
                (64 * 1024 + 1024 * 1024, 1024 * 1024),
            ]
        );
        remote.land_decode();
        assert!(halfblocks(&mut remote.app) > 0);
    }

    /// Bytes from elsewhere in the file than were asked for are not read as the ones
    /// that were, nor asked for again.
    #[test]
    fn an_answer_from_another_offset_is_dropped() {
        let file = png(640, 640, [10, 20, 30]);
        let elsewhere = |chunk: &mut FileChunk| chunk.offset += 1;

        let mut header = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        header.answer_one(&file, elsewhere);
        assert_eq!(image_rows(&header.app), 0);
        assert!(header.reads().is_empty());

        let mut body = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        body.answer_one(&file, |_| {});
        assert!(image_rows(&body.app) > 0);
        body.answer_one(&file, elsewhere);
        assert_eq!(image_rows(&body.app), 0);
        assert!(body.reads().is_empty());
    }

    /// A file that ends before the length it reported would be asked for the rest
    /// for ever.
    #[test]
    fn an_image_short_of_its_reported_length_is_given_up() {
        let mut remote = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        let file = png(640, 640, [10, 20, 30]);
        remote.answer_one(&file, |_| {});
        assert!(image_rows(&remote.app) > 0);

        remote.answer_one(&file, |chunk| chunk.bytes.clear());

        assert_eq!(image_rows(&remote.app), 0);
        assert!(remote.reads().is_empty());
    }

    /// The bytes of a decoded image are gone, so one evicted is read from the start.
    #[test]
    fn an_evicted_image_is_read_again_from_its_start() {
        let mut remote = Remote::previewing_with(
            PreviewImages::with_budget(1),
            Path::new(ROOT),
            "![logo](logo.png)\n",
        );
        let file = png(640, 640, [10, 20, 30]);
        let _ = remote.serve(&file, 1);
        remote.land_decode();
        assert!(halfblocks(&mut remote.app) > 0);

        let preview = remote.app.active;
        remote.app.push_tab(text_tab("other.rs", ""));
        for _ in 0..3 {
            remote.draw();
        }
        assert_eq!(remote.app.preview_images.ready_bytes(), 0, "evicted");
        remote.app.set_active(preview);
        remote.draw();

        let megabyte = 1024 * 1024;
        assert_eq!(
            remote.serve(&file, 1),
            [(0, megabyte), (megabyte, megabyte)]
        );
        remote.land_decode();
        assert!(halfblocks(&mut remote.app) > 0);
    }

    /// An image on screen whose file is deleted gives its rows back.
    #[test]
    fn an_image_that_goes_missing_turns_back_into_a_chip() {
        let mut remote = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        let _ = remote.serve(&png(16, 64, [1, 2, 3]), 1);
        remote.land_decode();
        remote.rewrap();
        assert_eq!(image_rows(&remote.app), 4);

        let reads = remote.reads();
        assert_eq!(reads.len(), 1, "a check");
        for read in &reads {
            remote.answer(read, Err("no such file".to_owned()));
        }
        remote.draw();

        assert_eq!(image_rows(&remote.app), 0);
        assert_eq!(halfblocks(&mut remote.app), 0);
    }

    /// A backend whose connection has closed.
    struct Closed;

    impl Backend for Closed {
        fn send(&self, _: RequestId, _: SessionCommand) -> Result<(), BackendError> {
            Err(BackendError::Closed)
        }

        fn next_id(&self) -> RequestId {
            RequestId(u64::MAX)
        }

        fn take_events(&self) -> Option<karet_session::EventRx> {
            None
        }
    }

    /// The rest of an image that cannot be asked for never comes, so it does not
    /// stay loading.
    #[test]
    fn an_image_whose_read_cannot_be_sent_turns_back_into_a_chip() {
        let mut remote = Remote::previewing(Path::new(ROOT), "![logo](logo.png)\n");
        let file = png(640, 640, [10, 20, 30]);
        for read in remote.reads() {
            remote.answer(&read, Ok(chunk(&file, 1, read.2, read.3)));
        }
        remote.app.backend = Some(Arc::new(Closed));

        remote.draw();
        remote.draw();

        assert!(remote.app.preview_images.pendings().is_empty());
        assert_eq!(image_rows(&remote.app), 0);
    }

    /// A document full of images leaves the connection room for the next edit.
    #[test]
    fn only_a_few_reads_are_unanswered_at_once() {
        let readme: String = (0..9).map(|i| format!("![i](pic{i}.png)\n\n")).collect();
        let mut remote = Remote::previewing(Path::new(ROOT), &readme);
        let reads = remote.reads();
        assert_eq!(reads.len(), 4);

        remote.answer(&reads[0], Err("no such file".to_owned()));
        remote.draw();
        assert_eq!(remote.reads().len(), 1, "one answered, one more sent");
    }
}
