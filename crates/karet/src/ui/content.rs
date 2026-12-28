use super::*;

mod color;
mod conflict_side;
pub(in crate::ui) mod diff;
mod overview;
mod scans;
pub(in crate::ui) mod select;
mod server_log;
#[cfg(feature = "svg")]
mod svg;
mod swatches;

/// Draw one pane's active tab into `area`. Returns the rect to reserve for a Kitty
/// image, if the active tab is an image on a Kitty terminal.
pub(super) fn draw_pane_content(
    f: &mut Frame,
    tabs: &mut [Tab],
    active: usize,
    ctx: &PaneCtx,
    area: Rect,
    hits: &mut ScrollHits,
) -> PaneContent {
    let theme = ctx.theme;
    let Some(tab) = tabs.get_mut(active) else {
        return PaneContent::default();
    };
    let word_wrap = tab.word_wrap(ctx.word_wrap);
    let markdown = tab.is_markdown();
    let previewing = tab.previewing();
    #[cfg(feature = "svg")]
    let svg_source = match tab.fill_caret {
        Some(_) => svg::Source::waiting(tab.fill_error.as_deref(), tab.fill_since),
        None => svg::Source::Loaded,
    };
    // Written by the image/PDF render arms; stays `None` (and non-`mut`) when neither
    // media feature is compiled in.
    #[cfg(any(feature = "images", feature = "pdf"))]
    let mut image_area = None;
    #[cfg(not(any(feature = "images", feature = "pdf")))]
    let image_area: Option<Rect> = None;
    let mut badge_rect = None;
    let mut file_hits = Vec::new();
    let mut dir_hits = Vec::new();
    let mut rail_rect = None;
    let mut collapse_hits = Vec::new();
    let mut blame_rect = None;
    let mut inlay_hits = Vec::new();
    let mut markdown_link_hits = Vec::new();
    let mut select_regions = Vec::new();
    let mut editor_rect = area;
    let mut markdown_preview_rect = Rect::default();
    let reservation = super::reservation::notice(tab);
    match &mut tab.kind {
        // A tab reserved for bytes that have not arrived.
        _ if reservation.is_some() => {
            super::reservation::draw(f, theme, area, reservation.flatten());
        },
        TabKind::Welcome => draw_welcome(f, theme, area),
        #[cfg(feature = "terminal")]
        TabKind::Terminal(pane) => {
            super::terminal::draw_terminal(f.buffer_mut(), theme, area, pane, ctx.editor_focused);
        },
        TabKind::Seam(state) => super::seam::draw_seam(f, theme, area, state, ctx.icon_style),
        TabKind::LanguageServers(view) => {
            draw_language_servers(f, theme, area, view, ctx.language_servers, hits)
        },
        // As with a full-pane Markdown preview below, the source gets no rect.
        #[cfg(feature = "svg")]
        TabKind::Code { .. }
            if tab.merge_conflict.is_none()
                && tab.svg_preview.as_ref().is_some_and(|p| p.full_pane) =>
        {
            (editor_rect, markdown_preview_rect) = (Rect::default(), area);
            svg::draw(f, theme, area, svg_source, tab.svg_preview.as_mut());
        },
        TabKind::Code {
            path,
            doc,
            buffer,
            text,
            highlights,
            semantic_blocks,
            folds,
            folded,
            decos,
            search_decos,
            ..
        } => {
            if let Some(conflict) = tab.merge_conflict.as_mut() {
                let fold_lines = crate::app::resolve_folds(folds, folded);
                let version = buffer.version();
                if tab
                    .conflict_decorations
                    .as_ref()
                    .is_none_or(|(cached, _)| *cached != version)
                {
                    tab.conflict_decorations =
                        Some((version, scans::conflict_decorations(buffer, text)));
                }
                let conflict_decorations = tab
                    .conflict_decorations
                    .as_ref()
                    .map_or(&[][..], |(_, decorations)| decorations.as_slice());
                let combined: Vec<Decoration> = decos
                    .iter()
                    .chain(search_decos.iter())
                    .chain(conflict_decorations.iter())
                    .cloned()
                    .collect();
                let diagnostics = doc
                    .and_then(|doc| ctx.diagnostics.get(&doc))
                    .map_or(&[][..], Vec::as_slice);
                editor_rect = draw_merge_conflict(
                    f,
                    theme,
                    area,
                    word_wrap,
                    buffer,
                    highlights,
                    semantic_blocks,
                    &fold_lines,
                    &combined,
                    diagnostics,
                    &mut tab.editor,
                    conflict,
                    ctx,
                    hits,
                );
            } else if let Some(preview) = tab.markdown_preview.as_mut().filter(|p| p.full_pane) {
                // The preview fills the pane, so the source gets no rect at all: a
                // click or wheel can never land on the hidden editor. A merge
                // conflict outranks it, as `App::full_pane_preview_active` mirrors.
                editor_rect = Rect::default();
                markdown_preview_rect = area;
                let source = (&**buffer, path.as_path(), tab.editor.scroll_line() as usize);
                let (links, region) = draw_editor_preview(f, ctx, area, source, preview, hits);
                markdown_link_hits = links;
                select_regions = vec![region];
            } else {
                if previewing && area.width >= 3 {
                    let columns = Layout::horizontal([
                        Constraint::Percentage(50),
                        Constraint::Length(1),
                        Constraint::Min(0),
                    ])
                    .split(area);
                    editor_rect = columns[0];
                    markdown_preview_rect = columns[2];
                    f.render_widget(
                        Block::default()
                            .borders(Borders::LEFT)
                            .border_style(theme.style(ThemeRole::IndentGuide)),
                        columns[1],
                    );
                }
                let fold_lines = crate::app::resolve_folds(folds, folded);
                let version = buffer.version();
                if tab
                    .conflict_decorations
                    .as_ref()
                    .is_none_or(|(cached, _)| *cached != version)
                {
                    tab.conflict_decorations =
                        Some((version, scans::conflict_decorations(buffer, text)));
                }
                let conflict_decorations = tab
                    .conflict_decorations
                    .as_ref()
                    .map_or(&[][..], |(_, decorations)| decorations.as_slice());
                // The highlight worker's ranges, published on the snapshot: reading
                // them copies nothing, however large the document.
                let table_lines = tab.markdown_table_lines.as_slice();
                // Local find and global search highlights are kept in separate
                // fields (so closing/rerunning one can't wipe the other) and
                // combined only here, at render time.
                let mut frame_decos =
                    swatches::frame_decorations(ctx, *doc, buffer, tab.editor.scroll_line(), area);
                frame_decos.extend(swatches::debug_decorations(ctx, path));
                // The lightbulb shares the marker lane too: after a breakpoint,
                // which is state the user set.
                frame_decos.extend(ctx.code_action_bulb.iter().cloned());
                let diagnostics = swatches::doc_diagnostics(ctx, *doc);
                let problems = swatches::problems(diagnostics);
                frame_decos.extend(karet_editor::diagnostic_signs(&problems));
                // Change markers draw in the change lane, reserved below while
                // `git.decorations` is on, so none of the above hides them.
                let line_changes = doc.and_then(|doc| ctx.line_changes?.get(&doc));
                frame_decos.extend(line_changes.into_iter().flatten().cloned());
                // Last, so a search match on a bracket keeps its own color.
                let cursors = tab.editor.cursors();
                frame_decos.extend(karet_editor::bracket_decorations(
                    buffer,
                    Some(highlights),
                    cursors,
                ));
                let combined: Vec<Decoration> = decos
                    .iter()
                    .chain(search_decos.iter())
                    .chain(conflict_decorations.iter())
                    .chain(ctx.definition_underline.iter())
                    .chain(ctx.occurrences.iter())
                    .chain(frame_decos.iter())
                    .cloned()
                    .collect();
                let (virtual_text, inlay_parts, blame_index, lens_lines) =
                    swatches::frame_virtual_text(ctx, *doc, buffer, (&problems, cursors));
                let editor = Editor::new(buffer)
                    .highlights(highlights)
                    .semantic_blocks(semantic_blocks)
                    .theme(theme)
                    .decorations(&combined)
                    .diagnostics(diagnostics)
                    .virtual_text(&virtual_text)
                    .virtual_lines(&lens_lines)
                    .folds(&fold_lines)
                    .focused(ctx.editor_focused)
                    .cell_caret(!ctx.graphical_cursor)
                    .word_wrap(word_wrap)
                    .tab_width(ctx.tab_width)
                    .unwrapped_lines(table_lines)
                    .change_lane(ctx.line_changes.is_some());
                let editor = ctx.display.apply(editor);
                let changes = line_changes.map_or(&[][..], Vec::as_slice);
                let found = decos.iter().chain(search_decos.iter());
                let markers = overview::scroll_markers(theme, &problems, changes, found, cursors);
                // Reserve the tracks before rendering, and keep `editor_rect` as the
                // reserved rect: it is the single value used both to paint the widget
                // and to map a click back to a caret, so shrinking it once keeps
                // render and hit-test in agreement. A soft-wrapped view has no
                // horizontal axis at all, so it reserves no bottom row.
                let (text_rect, tracks) = reserve_tracks(
                    editor_rect,
                    ScrollAxes {
                        vertical: true,
                        horizontal: !word_wrap,
                    },
                );
                editor_rect = text_rect;
                if let Some(error) = tab.fill_error.as_ref().filter(|_| tab.fill_caret.is_some()) {
                    // The session could not load the file: say so rather
                    // than leave an empty editor that ignores typing.
                    f.render_widget(
                        Paragraph::new(error.as_str())
                            .style(theme.style(ThemeRole::DiagnosticError)),
                        editor_rect,
                    );
                } else if tab.fill_caret.is_some() && tab.fill_since.is_some_and(Pending::visible) {
                    // The session is still loading the file: past the reveal
                    // delay, a muted placeholder replaces the empty editor.
                    f.render_widget(
                        Paragraph::new("Loading file…").style(theme.style(ThemeRole::Muted)),
                        editor_rect,
                    );
                } else {
                    f.render_stateful_widget(editor, editor_rect, &mut tab.editor);
                    let source = swatches::LinkSource {
                        buffer,
                        path,
                        markdown,
                        root: ctx.root,
                    };
                    swatches::source_link_osc8(
                        f.buffer_mut(),
                        &source,
                        &tab.editor,
                        &fold_lines,
                        editor_rect,
                    );
                }
                // Read the extents back after the render: the widget clamps the
                // offsets and measures the viewport as it paints, so the bar is
                // correct on the very first frame.
                hits.record_both(
                    tracks.paint_marked(
                        f.buffer_mut(),
                        ScrollbarStyles::from_theme(theme),
                        ScrollExtent::new(
                            buffer.line_count(),
                            tab.editor.scroll_line() as usize,
                            tab.editor.visible_lines() as usize,
                        ),
                        ScrollExtent::new(
                            tab.editor.longest_col() as usize,
                            tab.editor.scroll_col() as usize,
                            tab.editor.content_width().into(),
                        ),
                        &markers,
                    ),
                    ScrollSurface::TabRows,
                    ScrollSurface::TabColumns,
                );
                // The cells the widget actually painted the label in: after any
                // trailing inlay hint or fold marker, not at the end-of-line
                // caret, and only what a short slot left of it.
                if ctx.blame_clickable {
                    blame_rect = blame_index.and_then(|index| tab.editor.virtual_text_rect(index));
                }
                inlay_hits = swatches::inlay_hits(&inlay_parts, *doc, &tab.editor);
                if let Some(preview) = tab.markdown_preview.as_mut()
                    && markdown_preview_rect.width > 0
                {
                    let source = (&**buffer, path.as_path(), tab.editor.scroll_line() as usize);
                    let (links, region) =
                        draw_editor_preview(f, ctx, markdown_preview_rect, source, preview, hits);
                    markdown_link_hits = links;
                    select_regions = vec![region];
                }
                #[cfg(feature = "svg")]
                {
                    let preview = tab.svg_preview.as_mut();
                    svg::draw(f, theme, markdown_preview_rect, svg_source, preview);
                }
            }
        },
        TabKind::MarkdownPreview {
            path,
            buffer,
            wrapped,
            rendered,
            scroll,
            ..
        } => {
            let (links, region) = draw_markdown_preview(
                f,
                theme,
                area,
                MarkdownPreviewRender {
                    buffer,
                    wrapped,
                    rendered,
                    scroll,
                    hover: ctx.markdown_link_hover,
                    source: path,
                    root: ctx.root,
                    source_scroll: None,
                    free_scroll: false,
                    env: ctx.preview,
                    selection: ctx.selection,
                },
                hits,
                ScrollSurface::TabRows,
            );
            markdown_link_hits = links;
            select_regions = vec![region];
        },
        TabKind::Diff {
            file,
            loading_since,
            error,
            view,
            pager,
            ..
        } => match (file, &*error) {
            (Some(file), _) => {
                select_regions = diff::draw_diff(
                    f,
                    ctx,
                    area,
                    file,
                    *view,
                    &mut pager.scroll,
                    &mut pager.column,
                    hits,
                );
            },
            (None, Some(error)) => f.render_widget(
                Paragraph::new(error.as_str()).style(theme.style(ThemeRole::DiagnosticError)),
                area,
            ),
            // The diff is still being prepared: a stable, muted placeholder after
            // the shared reveal delay; nothing before it (fast paths never flash).
            (None, None) => {
                if loading_since.is_some_and(Pending::visible) {
                    f.render_widget(
                        Paragraph::new("Loading diff…").style(theme.style(ThemeRole::Muted)),
                        area,
                    );
                }
            },
        },
        TabKind::StashPreview { patch, pager, .. } => {
            let lines: Vec<Line> = patch
                .lines()
                .map(|line| Line::raw(line.to_string()))
                .collect();
            hits.record_both(
                draw_scrollable_lines(f, theme, area, lines, &mut pager.scroll, &mut pager.column),
                ScrollSurface::TabRows,
                ScrollSurface::TabColumns,
            );
        },
        TabKind::ServerLog {
            entries,
            loading_since,
            pager,
            ..
        } => {
            if entries.is_empty() {
                // Blank until the reveal delay, so a fast read never flashes.
                let placeholder = match loading_since {
                    Some(since) if since.visible() => "Loading log…",
                    Some(_) => "",
                    None => "Nothing logged yet.",
                };
                f.render_widget(
                    Paragraph::new(placeholder).style(theme.style(ThemeRole::Muted)),
                    area,
                );
            } else {
                let lines = server_log::lines(theme, entries);
                hits.record_both(
                    draw_scrollable_lines(
                        f,
                        theme,
                        area,
                        lines,
                        &mut pager.scroll,
                        &mut pager.column,
                    ),
                    ScrollSurface::TabRows,
                    ScrollSurface::TabColumns,
                );
            }
        },
        TabKind::Graph { title, view, pager } => draw_graph(
            f,
            theme,
            area,
            title,
            view,
            &mut pager.scroll,
            &mut pager.column,
            hits,
        ),
        TabKind::LoadedConfig { report, pager } => {
            draw_loaded_config(
                f,
                theme,
                area,
                report,
                &mut pager.scroll,
                &mut pager.column,
                hits,
            );
        },
        TabKind::Commit {
            detail,
            files,
            explain_since,
            view,
        } => {
            let painted = draw_commit(
                f,
                theme,
                area,
                detail,
                files,
                *explain_since,
                view,
                ctx.icon_style,
                hits,
            );
            badge_rect = painted.badge_rect;
            file_hits = painted.file_hits;
            dir_hits = painted.dir_hits;
            rail_rect = painted.rail_rect;
            collapse_hits = painted.collapse_hits;
            select_regions = painted.select_regions;
            select::commit_cards(
                f,
                theme,
                ctx.selection,
                &select_regions,
                &files.files,
                &view.toggled_files,
            );
        },
        TabKind::CommitLoading {
            rev,
            loading_since,
            error,
            pager,
        } => draw_commit_loading(
            f,
            theme,
            area,
            rev,
            *loading_since,
            error.as_deref(),
            &mut pager.scroll,
            &mut pager.column,
            hits,
        ),
        TabKind::Compare {
            base_label,
            head_label,
            merge_base,
            files,
            view,
        } => {
            let painted = draw_compare(
                f,
                theme,
                area,
                base_label,
                head_label,
                *merge_base,
                files,
                view,
                ctx.icon_style,
                hits,
            );
            file_hits = painted.file_hits;
            dir_hits = painted.dir_hits;
            rail_rect = painted.rail_rect;
            collapse_hits = painted.collapse_hits;
            select_regions = painted.select_regions;
            select::commit_cards(
                f,
                theme,
                ctx.selection,
                &select_regions,
                &files.files,
                &view.toggled_files,
            );
        },
        TabKind::CommitGraph {
            history_path,
            commits,
            rails,
            has_more,
            loading,
            loading_since,
            selected,
            compare_base: _,
            list_offset,
            column,
            list_rect,
        } => draw_commit_graph(
            f,
            theme,
            area,
            &CommitGraphInput {
                history_path: history_path.as_deref(),
                commits,
                rails,
                labels: ctx.ref_labels,
                repo_state: ctx.repo_state,
                has_more: *has_more,
                loading: *loading,
                loading_since: *loading_since,
                selected: *selected,
            },
            CommitGraphScroll {
                list_offset,
                column,
                list_rect,
            },
            hits,
        ),
        TabKind::Hex { bytes, scroll, .. } => {
            let rows = karet_fileview::hex::row_count(bytes);
            *scroll = (*scroll).min(rows.saturating_sub(1));
            let (dump, tracks) = reserve_tracks(area, ScrollAxes::VERTICAL);
            f.render_widget(HexView::new(bytes).scroll(*scroll).theme(theme), dump);
            select_regions = select::hex(f, theme, ctx.selection, dump, bytes, *scroll);
            hits.record(
                tracks.paint(
                    f.buffer_mut(),
                    ScrollbarStyles::from_theme(theme),
                    ScrollExtent::new(rows, *scroll, dump.height.into()),
                    ScrollExtent::default(),
                ),
                ScrollSurface::TabRows,
            );
        },
        #[cfg(feature = "images")]
        TabKind::Image { image, .. } => {
            if ctx.graphics == GraphicsProtocol::Kitty {
                // Paint the pane background so nothing shows through the image's margins.
                f.render_widget(
                    Block::default()
                        .style(Style::default().bg(theme.role(ThemeRole::Background).to_ratatui())),
                    area,
                );
                // Reserve an aspect-fit sub-rect so the image is not stretched; the app
                // flushes the Kitty escape after drawing.
                image_area = Some(fit_rect(area, image.width(), image.height()));
            } else {
                f.render_widget(ImageWidget::new(image), area);
            }
        },
        #[cfg(feature = "pdf")]
        TabKind::Document {
            path,
            doc,
            page_count,
            page,
            rendered,
            ..
        } => {
            let page_count = (*page_count).max(1);
            let idx = (*page).min(page_count - 1);
            *page = idx;
            if ctx.graphics == GraphicsProtocol::Kitty {
                // Rasterize the current page unless it is already cached.
                if !matches!(rendered.as_ref(), Some((i, _)) if *i == idx) {
                    *rendered = doc.render_page(idx, DOC_RENDER_SCALE).ok().map(|p| {
                        let (w, h) = (p.width(), p.height());
                        (idx, Image::from_rgba(p.into_rgba(), w, h))
                    });
                }
                // Paint the pane background so nothing shows through the page margins.
                f.render_widget(
                    Block::default()
                        .style(Style::default().bg(theme.role(ThemeRole::Background).to_ratatui())),
                    area,
                );
                // Reserve a one-row footer for the page indicator, then a scroll track
                // out of what is left. The bar tracks the current page's position in
                // the document, so one page is the whole "viewport".
                let footer_h = u16::from(page_count > 1 && area.height > 3);
                let body = Rect {
                    height: area.height - footer_h,
                    ..area
                };
                let (content, tracks) = reserve_tracks(
                    body,
                    ScrollAxes {
                        vertical: page_count > 1,
                        horizontal: false,
                    },
                );
                if let Some((_, img)) = rendered.as_ref() {
                    // Reserve an aspect-fit sub-rect so the page is not stretched.
                    image_area = Some(fit_rect(content, img.width(), img.height()));
                } else {
                    // Parsed, but this page failed to rasterize — show a neutral note.
                    f.render_widget(Placeholder::new(path, FileKind::Pdf, None, 0), content);
                }
                hits.record(
                    tracks.paint(
                        f.buffer_mut(),
                        ScrollbarStyles::from_theme(theme),
                        ScrollExtent::new(page_count, idx, 1),
                        ScrollExtent::default(),
                    ),
                    ScrollSurface::TabRows,
                );
                if footer_h == 1 {
                    let footer = Rect {
                        y: area.y + area.height - 1,
                        height: 1,
                        ..area
                    };
                    f.render_widget(
                        Paragraph::new(format!(
                            "Page {} / {}   ·   PgDn / PgUp",
                            idx + 1,
                            page_count
                        ))
                        .alignment(Alignment::Center)
                        .style(theme.style(ThemeRole::LineNumber)),
                        footer,
                    );
                }
            } else {
                // No Kitty graphics: attribute the limitation to the terminal.
                f.render_widget(Placeholder::requires_kitty(path), area);
            }
        },
        TabKind::Placeholder {
            path,
            kind,
            dims,
            len,
        } => {
            let mut widget = Placeholder::new(path, *kind, *dims, *len);
            // A too-large file can be opened anyway; surface the override right on
            // the placeholder, with the chord read from the keymap so it can't drift.
            if matches!(kind, FileKind::TooLarge { .. })
                && let Some(chord) = keymap::hint_for(Command::OpenAnyway, ChordStyle::Verbose)
            {
                widget = widget.hint(format!("Press {chord} to open anyway"));
            }
            f.render_widget(widget, area);
        },
        TabKind::LatexPreview {
            source,
            loading_since,
            error,
        } => {
            let message = error
                .as_deref()
                .or_else(|| loading_since.visible().then_some("Building LaTeX preview…"));
            if let Some(message) = message {
                let detail = source.file_name().map_or_else(
                    || source.display().to_string(),
                    |name| name.to_string_lossy().into_owned(),
                );
                f.render_widget(
                    Paragraph::new(format!("{message}\n{detail}"))
                        .alignment(Alignment::Center)
                        .style(theme.style(ThemeRole::Muted)),
                    area,
                );
            }
        },
    }
    PaneContent {
        editor_rect,
        markdown_preview_rect,
        image_area,
        badge_rect,
        file_hits,
        dir_hits,
        rail_rect,
        collapse_hits,
        blame_rect,
        inlay_hits,
        markdown_link_hits,
        select_regions,
    }
}

#[allow(clippy::too_many_arguments)] // the three editor panes share one render context
fn draw_merge_conflict(
    f: &mut Frame,
    theme: &Theme,
    area: Rect,
    word_wrap: bool,
    merged: &TextBuffer,
    highlights: &Highlights,
    semantic_blocks: &SemanticBlocks,
    folds: &[karet_editor::Fold],
    decorations: &[Decoration],
    diagnostics: &[Diagnostic],
    merged_editor: &mut EditorState,
    conflict: &mut MergeConflictState,
    ctx: &PaneCtx,
    hits: &mut ScrollHits,
) -> Rect {
    let rows = Layout::vertical([Constraint::Length(1), Constraint::Min(0)]).split(area);
    let columns = Layout::horizontal([
        Constraint::Ratio(1, 3),
        Constraint::Length(1),
        Constraint::Ratio(1, 3),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .split(rows[1]);
    let labels = Layout::horizontal([
        Constraint::Ratio(1, 3),
        Constraint::Length(1),
        Constraint::Ratio(1, 3),
        Constraint::Length(1),
        Constraint::Min(0),
    ])
    .split(rows[0]);
    let muted = theme.style(ThemeRole::Muted).add_modifier(Modifier::BOLD);
    let active = theme
        .style(ThemeRole::Foreground)
        .bg(theme.role(ThemeRole::Selection).to_ratatui())
        .add_modifier(Modifier::BOLD);
    f.render_widget(
        Paragraph::new(" CURRENT · read-only ").style(muted),
        labels[0],
    );
    f.render_widget(
        Paragraph::new(" MERGED · editable ").style(active),
        labels[2],
    );
    f.render_widget(
        Paragraph::new(" INCOMING · read-only ").style(muted),
        labels[4],
    );
    let divider_style = theme.style(ThemeRole::IndentGuide);
    f.render_widget(
        Block::default()
            .borders(Borders::LEFT)
            .border_style(divider_style),
        columns[1],
    );
    f.render_widget(
        Block::default()
            .borders(Borders::LEFT)
            .border_style(divider_style),
        columns[3],
    );

    conflict.current_editor.mirror_scroll(merged_editor);
    conflict.incoming_editor.mirror_scroll(merged_editor);
    conflict_side::draw_conflict_side(
        f,
        theme,
        columns[0],
        conflict.current.as_ref(),
        &mut conflict.current_editor,
        conflict.loading_since,
        conflict.error.as_deref(),
        word_wrap,
        ctx,
        hits,
    );
    conflict_side::draw_conflict_side(
        f,
        theme,
        columns[4],
        conflict.incoming.as_ref(),
        &mut conflict.incoming_editor,
        conflict.loading_since,
        conflict.error.as_deref(),
        word_wrap,
        ctx,
        hits,
    );
    let (decorations, messages) = swatches::merged_pane_diagnostics(
        ctx.display.inline_diagnostics(),
        decorations,
        diagnostics,
        merged_editor.cursors(),
    );
    let editor = Editor::new(merged)
        .highlights(highlights)
        .semantic_blocks(semantic_blocks)
        .theme(theme)
        .decorations(&decorations)
        .diagnostics(diagnostics)
        .virtual_text(&messages)
        .folds(folds)
        .focused(ctx.editor_focused)
        .cell_caret(!ctx.graphical_cursor)
        .word_wrap(word_wrap)
        .tab_width(ctx.tab_width);
    // The three panes are already narrow and share one horizontal offset, so this
    // view reserves vertical tracks only. The merged rect is returned shrunk: it is
    // the caller's `editor_rect`, and so also its click-to-caret mapping.
    let (merged_rect, tracks) = reserve_tracks(columns[2], ScrollAxes::VERTICAL);
    f.render_stateful_widget(ctx.display.apply(editor), merged_rect, merged_editor);
    hits.record(
        tracks.paint(
            f.buffer_mut(),
            ScrollbarStyles::from_theme(theme),
            ScrollExtent::new(
                merged.line_count(),
                merged_editor.scroll_line() as usize,
                merged_editor.visible_lines() as usize,
            ),
            ScrollExtent::default(),
        ),
        ScrollSurface::TabRows,
    );
    merged_rect
}
