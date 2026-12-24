use karet_core::EditCause;
use karet_core::HierarchyDirection;
use karet_core::NotificationKind;
use karet_core::Range;
use karet_editor::EditorState;
use karet_editor::Motion;
use karet_editor::editing;
use karet_session::DebugCommand;
use karet_session::DocumentCommand;
use karet_session::Indentation;
use karet_session::LocationKind;
use karet_session::NotebookCommand;
use karet_session::RangeSpec;
use karet_session::VcsAction;
use karet_session::VcsCommand;
use karet_session::WorkspaceCommand;
use karet_widgets::PaneId;
use karet_widgets::SplitDir;

use super::code_actions::ActionsFor;
use crate::app::App;
use crate::app::GRAPH_PAN_COLUMNS;
use crate::app::editor::column::ColumnStep;
use crate::app::notifications::Report;
use crate::app::state::CloseRequest;
use crate::app::state::SearchOption;
use crate::app::state::ZenRestore;
use crate::command::Command;
use crate::keymap::Focus;
use crate::keymap::SidebarPanel;
use crate::overlay::Overlay;
use crate::remote;
use crate::tab::SearchField;
use crate::tab::Tab;
use crate::tab::TabKind;

impl App {
    /// Apply a resolved [`Command`].
    pub(super) fn dispatch(&mut self, command: Command) {
        match command {
            Command::Quit => self.request_quit(),
            Command::ToggleSidebar => self.sidebar_visible = !self.sidebar_visible,
            Command::ToggleFocus => self.toggle_focus(),
            Command::SelectView(view) => self.select_view(view),
            Command::SelectPanel(panel) => {
                // Spelling is only a panel while spell check is on; naming it by
                // key or palette entry while it is off selects nothing.
                if panel == SidebarPanel::Spelling && !self.spelling_available() {
                    return;
                }
                if panel == SidebarPanel::Todos && !self.todos_available() {
                    return;
                }
                // The Hierarchy panel shows a tree a hierarchy command grew;
                // with none yet there is nothing to show.
                if panel == SidebarPanel::Hierarchy && !self.show_hierarchy() {
                    return;
                }
                self.sidebar_panel = panel;
                self.sidebar_visible = true;
                self.keyboard.focus_sidebar();
                // Lazily fetch the first commit-log page when Source Control opens.
                if panel == SidebarPanel::SourceControl && self.scm.log.is_empty() {
                    self.request_scm_log(0);
                }
                if panel == SidebarPanel::SourceControl {
                    self.request_repository_snapshot();
                }
                // Same lazy-first-load shape: opening Spelling with nothing to show
                // starts a scan rather than presenting an empty list.
                if panel == SidebarPanel::Spelling {
                    self.show_spelling();
                }
                // Same lazy-first-load shape for the Todos panel.
                if panel == SidebarPanel::Todos {
                    self.show_todos();
                }
                if panel == SidebarPanel::Problems {
                    self.show_problems();
                }
            },
            Command::NextProblem => self.goto_problem(true),
            Command::PrevProblem => self.goto_problem(false),
            Command::ProblemsFilter => self.problems_begin_filter(),
            Command::ProblemsCycleSeverity => self.problems_cycle_severity(),
            Command::ProblemsFilterAccept => self.problems_end_filter(false),
            Command::ProblemsFilterCancel => self.problems_end_filter(true),
            Command::OpenQuickOpen => self.open_quick_open(),
            Command::GoToSymbolInEditor => self.open_document_symbols(),
            Command::GoToSymbolInWorkspace => self.open_workspace_symbols(),
            Command::GoToLine => self.open_go_to_line(),
            Command::OpenRecentWorkspace => self.open_recent_workspace(),
            Command::OpenCommandPalette => self.open_overlay(Overlay::command_palette()),
            Command::OpenFind => self.open_find(),
            Command::OpenGlobalSearch => self.start_global_search(),
            Command::CloseTab => self.request_close_active_tab(),
            Command::GithubClosePage => {
                self.close_github_page();
            },
            Command::NextTab => self.next_tab(),
            Command::PrevTab => self.prev_tab(),
            Command::MoveTabLeft => self.move_active_tab(-1),
            Command::MoveTabRight => self.move_active_tab(1),
            Command::GoToTab(n) => self.go_to_tab(n),
            Command::CloseOtherTabs => self.guarded_close(CloseRequest::OtherTabs),
            Command::CloseTabsToRight => self.guarded_close(CloseRequest::TabsToRight),
            Command::CloseAllTabs => self.guarded_close(CloseRequest::AllTabs),
            Command::ReopenClosedTab => self.reopen_closed_tab(),
            Command::OpenAnyway => self.open_active_anyway(),
            Command::ToggleTerminal
            | Command::NewTerminal
            | Command::TerminalCopy
            | Command::TerminalPaste
            | Command::TerminalScrollPageUp
            | Command::TerminalScrollPageDown
            | Command::TerminalScrollToTop
            | Command::TerminalScrollToBottom => self.terminal_command(command),
            Command::RunTask => self.open_task_picker(),
            Command::DismissNotification => self.notifications.dismiss_latest(),
            Command::DismissAllNotifications => self.notifications.dismiss_all(),
            Command::MarkdownPreviewSide => self.open_markdown_preview_side(),
            Command::MarkdownPreviewFullPane => self.toggle_markdown_preview_full_pane(),
            Command::FormatMarkdownTables => self.format_markdown_tables(),
            Command::LatexBuildPreview => self.build_latex_preview(),
            Command::SplitRight => self.split_focused(SplitDir::Right),
            Command::SplitDown => self.split_focused(SplitDir::Down),
            Command::FocusNextPane => self.focus_pane_cycle(true),
            Command::FocusPrevPane => self.focus_pane_cycle(false),
            Command::ResizePaneLeft => self.resize_focused_pane(SplitDir::Left),
            Command::ResizePaneRight => self.resize_focused_pane(SplitDir::Right),
            Command::ResizePaneUp => self.resize_focused_pane(SplitDir::Up),
            Command::ResizePaneDown => self.resize_focused_pane(SplitDir::Down),
            Command::Copy => self.copy_selection(),
            Command::CopyPath => self.copy_path(false),
            Command::CopyRelativePath => self.copy_path(true),
            Command::RevealActiveInExplorer => self.reveal_active_in_explorer(),
            Command::CopyRemoteFileUrl => self.copy_remote_link(remote::LinkKind::RemoteFile),
            Command::CopyGithubPermalink => {
                self.copy_remote_link(remote::LinkKind::GithubPermalink);
            },
            Command::CopyGithubHeadLink => {
                self.copy_remote_link(remote::LinkKind::GithubHeadLink);
            },
            Command::OpenChangesWithPrevious => self.open_changes_with("HEAD", "HEAD"),
            Command::OpenChangesWithRevision => self.open_changes_pick_revision(),
            Command::OpenChangesWithBranch => self.open_changes_pick_branch(),
            Command::SidebarUp => self.sidebar_step(-1),
            Command::SidebarDown => self.sidebar_step(1),
            Command::SidebarActivate => self.sidebar_activate(),
            Command::SidebarCollapse => self.sidebar_collapse(),
            Command::SidebarToggleExpand => self.sidebar_toggle_expand(),
            Command::ToggleOutline => self.toggle_outline(),
            Command::ToggleZenMode => self.toggle_zen_mode(),
            Command::ToggleMaximizePane => self.toggle_maximize_pane(),
            Command::OutlineUp => self.outline_step(-1),
            Command::OutlineDown => self.outline_step(1),
            Command::OutlineActivate => self.outline_activate(),
            Command::OutlineCollapse => self.outline_collapse(),
            Command::CaretUp => self.caret_motion(false, Motion::Up),
            Command::CaretDown => self.caret_motion(false, Motion::Down),
            Command::CaretLeft => self.caret_motion(false, Motion::Left),
            Command::CaretRight => self.caret_motion(false, Motion::Right),
            Command::SelectUp => self.caret_motion(true, Motion::Up),
            Command::SelectDown => self.caret_motion(true, Motion::Down),
            Command::SelectLeft => self.caret_motion(true, Motion::Left),
            Command::SelectRight => self.caret_motion(true, Motion::Right),
            Command::CaretWordLeft => self.caret_motion(false, Motion::WordLeft),
            Command::CaretWordRight => self.caret_motion(false, Motion::WordRight),
            Command::CaretLineStart => self.caret_motion(false, Motion::LineStart),
            Command::CaretLineEnd => self.caret_motion(false, Motion::LineEnd),
            Command::CaretDocStart => self.caret_motion(false, Motion::DocStart),
            Command::CaretDocEnd => self.caret_motion(false, Motion::DocEnd),
            Command::CaretPageUp => self.caret_page(Motion::PageUp),
            Command::CaretPageDown => self.caret_page(Motion::PageDown),
            Command::SelectWordLeft => self.caret_motion(true, Motion::WordLeft),
            Command::SelectWordRight => self.caret_motion(true, Motion::WordRight),
            Command::SelectLineStart => self.caret_motion(true, Motion::LineStart),
            Command::SelectLineEnd => self.caret_motion(true, Motion::LineEnd),
            Command::SelectDocStart => self.caret_motion(true, Motion::DocStart),
            Command::SelectDocEnd => self.caret_motion(true, Motion::DocEnd),
            Command::SelectPageUp => self.caret_motion(true, Motion::PageUp),
            Command::SelectPageDown => self.caret_motion(true, Motion::PageDown),
            Command::EditorSelectAll => {
                if !self.select_all_modal_text() {
                    self.editor_select_all();
                }
            },
            Command::AddCursorAbove => self.add_cursor_vertical(true),
            Command::AddCursorBelow => self.add_cursor_vertical(false),
            Command::ColumnSelectUp => self.column_select_step(ColumnStep::Up),
            Command::ColumnSelectDown => self.column_select_step(ColumnStep::Down),
            Command::ColumnSelectLeft => self.column_select_step(ColumnStep::Left),
            Command::ColumnSelectRight => self.column_select_step(ColumnStep::Right),
            Command::AddCursorNextOccurrence => self.caret_op(EditorState::add_next_occurrence),
            Command::SelectAllOccurrences => self.caret_op(EditorState::select_all_occurrences),
            Command::SkipOccurrence => self.caret_op(EditorState::skip_occurrence),
            Command::UndoCaretOperation => self.caret_op(|editor, buffer| {
                editor.undo_caret_operation(buffer);
            }),
            Command::AddCursorsToLineEnds => self.caret_op(EditorState::add_cursors_to_line_ends),
            Command::GoToBracket => self.bracket_command(false),
            Command::SelectToBracket => self.bracket_command(true),
            Command::ExpandSelection => self.expand_selection(),
            Command::ShrinkSelection => self.shrink_selection(),
            Command::CollapseCarets => self.collapse_carets_or_unfocus(),
            Command::EnterNormalMode => self.vi_enter_normal(),
            Command::ScrollUp => self.scroll_lines(-1),
            Command::ScrollDown => self.scroll_lines(1),
            Command::PageUp => {
                self.scroll_lines(-i32::from(self.last_frame.main_rect.height.max(1)))
            },
            Command::PageDown => {
                self.scroll_lines(i32::from(self.last_frame.main_rect.height.max(1)))
            },
            Command::Top => self.scroll_edge(true),
            Command::Bottom => self.scroll_edge(false),
            Command::ToggleDiffLayout => self.toggle_diff_layout(),
            Command::StageHunk => self.stage_hunk_at_viewport(false),
            Command::UnstageHunk => self.stage_hunk_at_viewport(true),
            Command::ToggleFold => self.toggle_fold(),
            Command::FoldAll => self.fold_all(),
            Command::UnfoldAll => self.unfold_all(),
            Command::FoldLevel(level) => self.fold_level(level),
            Command::FoldRecursively => self.fold_recursively(),
            Command::UnfoldRecursively => self.unfold_recursively(),
            Command::FoldAllComments => self.fold_kind(karet_core::FoldKind::Comment),
            Command::FoldAllImports => self.fold_kind(karet_core::FoldKind::Imports),
            Command::NextChangedFile => self.step_changed_file(1),
            Command::PrevChangedFile => self.step_changed_file(-1),
            Command::OpenDiffFile => self.open_diff_file(),
            Command::TriggerCompletion => self.trigger_completion(true),
            Command::NextInlineCompletion => self.cycle_inline_completion(true),
            Command::PrevInlineCompletion => self.cycle_inline_completion(false),
            Command::CopilotSignIn => self.copilot_account(true),
            Command::CopilotSignOut => self.copilot_account(false),
            Command::Hover => self.request_hover(),
            Command::SignatureHelp => self.request_signature_help(true),
            Command::ToggleInlayHints => self.toggle_inlay_hints(),
            Command::ShowDiagnostic => self.show_diagnostic(),
            Command::DebugStart => self.debug_start_or_continue(),
            Command::DebugStop => self.debug_send(DebugCommand::Stop),
            Command::DebugPause => self.debug_send(DebugCommand::Pause),
            Command::DebugToggleBreakpoint => self.debug_toggle_breakpoint(),
            Command::DebugStepOver => self.debug_step(DebugCommand::StepOver),
            Command::DebugStepIn => self.debug_step(DebugCommand::StepIn),
            Command::DebugStepOut => self.debug_step(DebugCommand::StepOut),
            Command::DebugEvaluatePrompt => self.debug_evaluate_prompt(),
            Command::NotebookRunAll => self.notebook_run_all(),
            Command::NotebookInterrupt => self.debug_send(NotebookCommand::Interrupt),
            Command::NotebookRestartKernel => self.debug_send(NotebookCommand::Restart),
            Command::ToggleLineComment => self.toggle_comment(false),
            Command::ToggleBlockComment => self.toggle_comment(true),
            Command::ToggleBold => {
                self.toggle_markdown_surround("**", Some(Command::ToggleSidebar));
            },
            Command::ToggleItalic => self.toggle_markdown_surround("*", None),
            Command::ToggleStrikethrough => self.toggle_markdown_surround("~~", None),
            Command::ToggleInlineCode => self.toggle_markdown_surround("`", None),
            Command::ToggleTaskCheckbox => self.toggle_task_checkbox(),
            Command::MarkdownTocCreate => self.markdown_toc(true),
            Command::MarkdownTocUpdate => self.markdown_toc(false),
            Command::MarkdownHeadingUp => self.markdown_heading_shift(1),
            Command::MarkdownHeadingDown => self.markdown_heading_shift(-1),
            Command::MarkdownLintFixAll => self.markdown_lint_fix_all(),
            Command::TodoScan => self.scan_workspace_todos(),
            Command::DepsRefresh => self.deps_refresh(),
            Command::DepsUpdate => self.deps_update_at_caret(),
            Command::DepsUpdateAll => self.deps_update_all(),
            Command::CommitGraphMenu => self.commit_graph_menu(),
            Command::CommitGraphTag => self.commit_graph_tag(),
            Command::CommitGraphCherryPick => {
                self.commit_graph_op("cherry-pick", |rev| VcsAction::CherryPick { rev });
            },
            Command::CommitGraphRevert => {
                self.commit_graph_op("revert", |rev| VcsAction::Revert { rev });
            },
            Command::CommitGraphResetSoft => {
                self.commit_graph_op("soft reset", |rev| VcsAction::Reset {
                    mode: karet_vcs::ResetMode::Soft,
                    rev,
                });
            },
            Command::CommitGraphResetMixed => {
                self.commit_graph_op("mixed reset", |rev| VcsAction::Reset {
                    mode: karet_vcs::ResetMode::Mixed,
                    rev,
                });
            },
            Command::CommitGraphResetHard => self.commit_graph_reset_hard(),
            Command::CommitGraphInteractiveRebase => self.commit_graph_interactive_rebase(),
            Command::CommitGraphCheckout => {
                self.commit_graph_op("detached checkout", |rev| VcsAction::CheckoutDetached {
                    rev,
                });
            },
            Command::ScmFetch => self.scm_fetch(),
            Command::CommitToggleFileReviewed => self.commit_toggle_reviewed(),
            Command::CommitFoldFileTree => self.set_commit_dirs_collapsed(true),
            Command::CommitUnfoldFileTree => self.set_commit_dirs_collapsed(false),
            Command::CommitGraphCopyIssueUrls => self.commit_graph_copy_issue_urls(),
            Command::TodoToggleGrouping => self.todos_toggle_grouping(),
            Command::GoToDefinition => self.request_definition(),
            Command::OpenLinkAtCaret => self.open_link_at_caret(),
            Command::GoToDeclaration => self.request_locations(Some(LocationKind::Declaration)),
            Command::GoToTypeDefinition => {
                self.request_locations(Some(LocationKind::TypeDefinition));
            },
            Command::GoToImplementation => {
                self.request_locations(Some(LocationKind::Implementation));
            },
            Command::FindReferences => self.request_locations(Some(LocationKind::References)),
            Command::ShowIncomingCalls => self.open_hierarchy(HierarchyDirection::IncomingCalls),
            Command::ShowOutgoingCalls => self.open_hierarchy(HierarchyDirection::OutgoingCalls),
            Command::ShowSupertypes => self.open_hierarchy(HierarchyDirection::Supertypes),
            Command::ShowSubtypes => self.open_hierarchy(HierarchyDirection::Subtypes),
            Command::HierarchyExpand => self.hierarchy_expand(),
            Command::RenameSymbol => self.start_rename(),
            Command::RenameSubmit => self.rename_submit(),
            Command::RenameCancel => self.rename_cancel(),
            Command::FormatDocument => self.format_active(false),
            Command::FormatSelection => self.format_active(true),
            Command::StartLinkedEditing => self.start_linked_editing(),
            Command::ToggleFormatOnType => self.toggle_format_on_type(),
            Command::CodeActions => self.request_code_actions(&[], ActionsFor::Menu),
            Command::SourceAction => self.request_code_actions(&["source"], ActionsFor::Menu),
            Command::OrganizeImports => self.request_code_actions(
                &["source.organizeImports"],
                ActionsFor::First("organize imports"),
            ),
            Command::FixAll => {
                self.request_code_actions(&["source.fixAll"], ActionsFor::First("fix all"));
            },
            Command::JumpBack => self.jump_back(),
            Command::JumpForward => self.jump_forward(),
            Command::InsertChar(c) => {
                if !self.try_inline_macro(karet_syntax::InlineMacroTrigger::Character(c)) {
                    // A commit character accepts the selected candidate first,
                    // then is typed after it.
                    self.commit_completion_on(c);
                    // Brackets and quotes pair, wrap, and type over first.
                    if !self.type_auto_paired(c) {
                        let s = c.to_string();
                        self.submit_edit_with_cause(
                            EditCause::Type,
                            move |caret, sel, _b, base| Some(editing::insert(caret, sel, base, &s)),
                        );
                    }
                    self.maybe_auto_complete(c);
                    self.maybe_signature_help(c);
                    self.maybe_format_on_type(c);
                }
            },
            Command::InsertNewline => {
                // Markdown list items continue themselves (marker, numbering,
                // checkbox); Enter between a bracket pair opens an indented
                // line; everything else gets the ordinary auto-indent, from the
                // language's indent query where it has one.
                if !self.markdown_insert_newline() {
                    let syntax = self.syntax_indent();
                    if !self.newline_auto_paired(syntax.as_ref()) {
                        self.submit_edit_with_cause(
                            EditCause::Newline,
                            move |caret, sel, buf, base| {
                                let range = sel.unwrap_or(Range {
                                    start: caret,
                                    end: caret,
                                });
                                let indent = syntax.as_ref().and_then(|s| s.for_range(buf, range));
                                Some(editing::newline_indented(
                                    caret,
                                    sel,
                                    buf,
                                    base,
                                    indent.as_deref(),
                                ))
                            },
                        );
                    }
                }
                self.maybe_format_on_type('\n');
            },
            Command::Indent => self.indent_or_toggle_focus(),
            Command::Outdent => self.reindent(true),
            Command::SelectIndentation => self.open_indentation_picker(),
            Command::DetectIndentation => self.set_indentation(None),
            Command::IndentWithTabs => self.set_indentation(Some(Indentation::Tabs)),
            Command::IndentWithSpaces(size) => {
                self.set_indentation(Some(Indentation::Spaces(u16::from(size))));
            },
            Command::DeleteBackward => {
                if !self.backspace_auto_paired() {
                    self.submit_edit_with_cause(EditCause::Delete, editing::backspace);
                }
            },
            Command::DeleteForward => {
                self.submit_edit_with_cause(EditCause::Delete, editing::delete_forward);
            },
            Command::DeleteWordBackward => {
                self.submit_edit_with_cause(EditCause::Delete, editing::delete_word_backward);
            },
            Command::DeleteWordForward => {
                self.submit_edit_with_cause(EditCause::Delete, editing::delete_word_forward);
            },
            Command::Undo => self.send_history(true),
            Command::Redo => self.send_history(false),
            Command::Save => self.save_active(),
            Command::SaveWithoutFormatting => self.save_active_without_formatting(),
            Command::Cut => self.cut(),
            Command::Paste => self.paste_from_clipboard(),
            Command::SelectExtendUp => self.sidebar_select_extend(-1),
            Command::SelectExtendDown => self.sidebar_select_extend(1),
            Command::SelectToggle => self.sidebar_select_toggle(),
            Command::SelectAll => self.sidebar_select_all(),
            Command::ScmStage => self.scm_send_paths(|paths| VcsCommand::Stage { paths }),
            Command::ScmUnstage => self.scm_send_paths(|paths| VcsCommand::Unstage { paths }),
            Command::ScmToggleStage => self.scm_toggle_stage(),
            Command::ScmStageAll => self.send_command(VcsCommand::StageAll),
            Command::ScmUnstageAll => self.send_command(VcsCommand::UnstageAll),
            Command::ScmDiscard => self.scm_arm_discard(),
            Command::ScmCommit => self.scm_open_commit_input(),
            Command::ScmRefresh => {
                self.send_command(VcsCommand::Refresh);
                self.request_repository_snapshot();
            },
            Command::ScmSync => self.run_vcs_action(VcsAction::Sync),
            Command::ScmMenu => self.open_scm_menu(),
            Command::ScmSwitchBranch => self.open_branch_picker(),
            Command::ScmCreateBranch => self.open_create_branch_form(),
            Command::ScmPickPullRequest => self.open_pull_request_picker(),
            Command::ScmUndoCommit => {
                self.run_vcs_action(VcsAction::UndoCommit {
                    allow_upstream: false,
                });
            },
            Command::ScmStash => self.open_stash_form(),
            Command::ScmManageStashes => self.open_stash_manager(),
            Command::ScmPublish => self.publish_current_branch(),
            Command::ScmRenameBranch => self.prompt_rename_current_branch(),
            Command::ScmDeleteBranch => self.open_delete_branch_picker(),
            Command::ScmDeleteRemoteBranch => self.open_delete_remote_branch_picker(),
            Command::ScmContinue => self.run_vcs_action(VcsAction::Continue),
            Command::ScmAbort => self.run_vcs_action(VcsAction::Abort),
            Command::ScmSkip => self.run_vcs_action(VcsAction::Skip),
            Command::ToggleInlineBlame => self.toggle_live_blame(),
            Command::OpenBlameDetail => self.open_live_blame_detail(),
            Command::ShowLoadedConfig => {
                if self.backend.is_some() {
                    self.send_command(WorkspaceCommand::LoadedConfig);
                } else {
                    self.open_loaded_config(self.loaded_config.clone());
                }
            },
            Command::SelectColorTheme => self.open_theme_picker(),
            Command::ManageLanguageServers => self.open_language_servers(),
            Command::CheckLanguageServerUpdates => {
                self.open_language_servers();
                self.check_all_language_servers();
            },
            Command::ShowLanguageServerLog => self.show_language_server_log(),
            Command::CancelLanguageServerWork => self.cancel_language_server_work(),
            Command::LanguageServerUp => self.language_server_select(-1),
            Command::LanguageServerDown => self.language_server_select(1),
            Command::LanguageServerRefresh => self.refresh_language_servers(),
            Command::LanguageServerCheckSelected => self.check_selected_language_server(),
            Command::LanguageServerCheckAll => self.check_all_language_servers(),
            Command::LanguageServerPrimaryAction => self.language_server_primary_action(),
            Command::LanguageServerRestart => self.restart_selected_language_server(),
            Command::LanguageServerUninstall => self.uninstall_selected_language_server(),
            Command::LanguageServerFilter => self.prompt_language_server_filter(),
            Command::LanguageServerUndecline => self.undecline_selected_language_server(),
            Command::ExplorerNewFile => self.explorer_begin_new(false),
            Command::ExplorerNewFolder => self.explorer_begin_new(true),
            Command::ExplorerRename => self.explorer_begin_rename(),
            Command::ExplorerRefresh => self.explorer_refresh(),
            Command::ExplorerCollapseAll => self.explorer.collapse_all(),
            Command::ExplorerCopy => self.explorer_copy_files(),
            Command::ExplorerCut => self.explorer_cut_files(),
            Command::ExplorerPaste => self.explorer_paste_files(),
            Command::ExplorerDuplicate => self.explorer_duplicate_files(),
            Command::ExplorerDelete => self.explorer_arm_delete(),
            Command::ExplorerCopyPath => self.explorer_copy_path(false),
            Command::ExplorerCopyRelativePath => self.explorer_copy_path(true),
            Command::ExplorerOpenContextMenu => self.open_context_menu_for_selection(),

            // Modal-scoped commands (resolved only while a modal context is active).
            Command::OverlayUp => {
                if let Some(overlay) = self.keyboard.overlay_mut() {
                    overlay.select_up();
                }
            },
            Command::OverlayDown => {
                if let Some(overlay) = self.keyboard.overlay_mut() {
                    overlay.select_down();
                }
            },
            Command::OverlayAccept => self.overlay_accept(),
            Command::OverlayCancel => {
                self.close_overlay();
            },
            Command::FindNext => self.find_step(1),
            Command::FindPrev => self.find_step(-1),
            Command::FindCancel => self.close_find(),
            Command::FindSubmit => {
                let searching =
                    self.active_find().map(|find| find.field) == Some(SearchField::Find);
                // In a modal preset, Enter in the query accepts the match the
                // typing already moved to and hands the keys back to the
                // editor, as vim's `/` does; `n`/`N` go on from there.
                if searching && self.keymap_preset().is_modal() {
                    if let Some(find) = self.active_find_mut() {
                        find.focused = false;
                    }
                } else {
                    self.find_submit();
                }
            },
            Command::FindReplaceAll => self.find_replace_all(),
            Command::FindToggleReplace => self.find_toggle_replace(),
            Command::FindToggleField => self.find_toggle_field(),
            Command::FindToggleRegex => self.find_toggle_option(SearchOption::Regex),
            Command::FindToggleCase => self.find_toggle_option(SearchOption::Case),
            Command::FindToggleWord => self.find_toggle_option(SearchOption::Word),
            Command::FindTogglePreserveCase => self.find_toggle_option(SearchOption::PreserveCase),
            Command::FindToggleInSelection => self.find_toggle_option(SearchOption::InSelection),
            Command::FindSelectAllMatches => self.find_select_all_matches(),
            Command::CommitSubmit => self.commit_submit(),
            Command::CommitCancel => self.commit_cancel(),
            Command::CommitConsoleClose => self.commit_console_dismiss(),
            Command::CommitConsoleCancel => self.commit_console_cancel(),
            Command::CommitConsoleShow => self.commit_console_reopen(),
            Command::CommitGenerate => self.commit_generate(),
            Command::CommitGenerateUndo => {
                self.commit_generate_undo();
            },
            Command::CommitConfigureAi => self.open_ai_commit_form(),
            Command::ExplorerEditSubmit => self.explorer_commit_edit(),
            Command::ExplorerEditCancel => self.explorer.cancel_edit(),
            Command::ContextMenuUp => self.context_menu_step(-1),
            Command::ContextMenuDown => self.context_menu_step(1),
            Command::ContextMenuAccept => self.accept_context_menu(),
            Command::ContextMenuCancel => self.close_context_menu(),
            Command::ConfirmUp => self.confirm_step(-1),
            Command::ConfirmDown => self.confirm_step(1),
            Command::ConfirmAccept => self.confirm_accept(),
            Command::ConfirmCancel => self.confirm_cancel(),
            Command::CloseConfirmSave => self.close_save(),
            Command::CloseConfirmDiscard => self.close_discard(),
            Command::RecoverSwaps => {
                // Open a tab for each backed-up file first (so the recovered content
                // has somewhere to land), then ask the backend to restore the buffers.
                if let Some(swaps) = self.pending_swaps.take() {
                    for info in &swaps {
                        self.open_path(&info.original);
                    }
                    self.notify(
                        Report::Outcome,
                        NotificationKind::Io,
                        format!("recovering {} file(s)…", swaps.len()),
                    );
                }
                self.send_command(DocumentCommand::RecoverSwaps);
            },
            Command::DiscardSwaps => {
                self.pending_swaps = None;
                self.send_command(DocumentCommand::DiscardSwaps);
            },
            Command::CloseConfirmCancel => self.cancel_close(),
            Command::DismissSwaps => {
                self.pending_swaps = None;
                self.notify(
                    Report::Outcome,
                    NotificationKind::Io,
                    "recovery dismissed (backups kept)",
                );
            },
            Command::ShowDependencyGraph => {
                self.notify(
                    Report::Activity,
                    NotificationKind::System,
                    "building dependency graph…",
                );
                self.send_command(WorkspaceCommand::DependencyGraph);
            },
            Command::SeamNextRow => self.seam_move_row(1),
            Command::SeamPrevRow => self.seam_move_row(-1),
            Command::SeamNextColumn => self.seam_move_column(1),
            Command::SeamPrevColumn => self.seam_move_column(-1),
            Command::SeamEnter => self.seam_enter(),
            Command::SeamWiden => self.seam_widen(),
            Command::SeamOpenSource => self.open_seam_selection(),
            Command::SeamToggleFocus => self.seam_toggle_focus(),
            Command::SeamFocusQuery => self.seam_focus_query(),
            Command::SeamEscape => self.seam_escape(),
            Command::SeamLens1 => self.seam_toggle_lens(0),
            Command::SeamLens2 => self.seam_toggle_lens(1),
            Command::SeamLens3 => self.seam_toggle_lens(2),
            Command::SeamLens4 => self.seam_toggle_lens(3),
            Command::SeamLens5 => self.seam_toggle_lens(4),
            Command::SeamClearLenses => self.seam_clear_lenses(),
            Command::ShowSeamView => self.open_seam_view(),
            Command::ShowSeamViewAt => self.open_seam_view_picker(),
            Command::SeamConfiguration => self.seam_configuration(),
            Command::SeamCopyIdentity => self.seam_copy_identity(),
            Command::SeamCopyQuery => self.seam_copy_query(),
            Command::SeamSync => self.seam_sync(),
            Command::SeamForceSync => self.seam_force_sync(),
            Command::ShowCommitGraph => self.open_commit_graph(),
            Command::CommitGraphNext => self.graph_select(1),
            Command::CommitGraphPrev => self.graph_select(-1),
            Command::CommitGraphOpen => self.graph_open_selected(),
            Command::CommitGraphPanLeft => self.scroll_columns(-GRAPH_PAN_COLUMNS),
            Command::CommitGraphPanRight => self.scroll_columns(GRAPH_PAN_COLUMNS),
            Command::OpenCommitByHash => self.open_rev_input(),
            Command::RevInputSubmit => self.rev_submit(),
            Command::RevInputCancel => self.rev_cancel(),
            Command::ShowFileHistory => self.open_file_history(),
            Command::DiffUnpushed => self.open_range(RangeSpec::Unpushed),
            Command::DiffSinceBase => self.open_range(RangeSpec::SinceBase { base: None }),
            Command::CommitGraphMarkBase => self.graph_mark_base(),
            Command::CommitGraphCompare => self.graph_compare(),
            Command::SpellingScan => self.scan_workspace_spelling(),
            Command::SearchSelectUp => self.search_select(-1),
            Command::SearchSelectDown => self.search_select(1),
            Command::SearchOpen => self.open_selected_result(),
            Command::SearchBeginInput => self.search.input = true,
            // Leave the panel, as this command's own label and hint say. It set
            // `should_quit` until now, so Esc while browsing results quit karet.
            Command::SearchQuit => {
                self.search.input = false;
                self.keyboard.focus_editor();
            },
            Command::SearchExpand => self.search_expand(),
            Command::SearchCollapse => self.search_collapse(),
            Command::SearchToggleAll => self.search_toggle_all(),
            Command::SearchToggleFilters => self.search_toggle_filters(),
            Command::SearchRun => self.run_search_query(),
            Command::SearchEndInput => self.search.input = false,
            Command::SearchToggleReplace => self.search_toggle_replace(),
            Command::SearchToggleField => self.search_toggle_field(),
            Command::SearchReplaceAll => self.search_replace_all(),
            Command::SearchToggleRegex => self.search_toggle_regex(),
            Command::SearchToggleCase => self.search_toggle_case(),
            Command::SearchToggleWord => self.search_toggle_word(),
        }
    }

    /// PageUp / PageDown in the editor layer: move the caret a page in a code tab.
    ///
    /// Every other tab the editor layer serves has no caret — a PDF document, an
    /// image, a placeholder — so there the key keeps its scroll-only page turn
    /// (a PDF turns one page), exactly as `PageUp` / `PageDown` do.
    fn caret_page(&mut self, motion: Motion) {
        let is_code = self
            .tabs
            .get(self.active)
            .is_some_and(|tab| matches!(tab.kind, TabKind::Code { .. }));
        if is_code {
            self.caret_motion(false, motion);
        } else {
            let page = i32::from(self.last_frame.main_rect.height.max(1));
            self.scroll_lines(if motion == Motion::PageUp {
                -page
            } else {
                page
            });
        }
    }

    /// Go to Bracket (`select == false`) or Select to Bracket in the active code
    /// tab, reading strings and comments from its syntax highlights.
    fn bracket_command(&mut self, select: bool) {
        let Some(Tab {
            kind: TabKind::Code {
                buffer, highlights, ..
            },
            editor,
            ..
        }) = self.tabs.get_mut(self.active)
        else {
            return;
        };
        if select {
            editor.select_to_bracket(buffer, Some(highlights));
        } else {
            editor.go_to_bracket(buffer, Some(highlights));
        }
    }

    /// Enter or leave Zen Mode.
    ///
    /// Entering hides the sidebar and the outline here, and the view switcher
    /// and status bar where the frame is laid out; focus moves to the editor when
    /// it sat on a panel that just vanished. A panel opened while Zen Mode is on
    /// (Ctrl+Shift+F, say) still shows, so no command strands focus somewhere
    /// invisible. Leaving shows again what entering hid, and keeps open whatever
    /// was opened meanwhile.
    pub(super) fn toggle_zen_mode(&mut self) {
        if let Some(restore) = self.modes.zen.take() {
            self.sidebar_visible |= restore.sidebar;
            if restore.outline && !self.outline.visible {
                self.outline.visible = true;
                self.request_active_outline();
                self.sync_outline_selection();
            }
            return;
        }
        self.modes.zen = Some(ZenRestore {
            sidebar: self.sidebar_visible,
            outline: self.outline.visible,
        });
        self.sidebar_visible = false;
        self.outline.visible = false;
        self.outline.overlay = false;
        if matches!(self.keyboard.focus(), Focus::Sidebar | Focus::Outline) {
            self.keyboard.focus_editor();
        }
    }

    /// Draw the focused pane alone across the content area, or tile every pane
    /// again. With a single pane there is nothing to maximise, so it stays off.
    pub(super) fn toggle_maximize_pane(&mut self) {
        self.modes.maximized = match self.maximized_pane() {
            None if self.layout.pane_count() > 1 => Some(self.focus_pane()),
            _ => None,
        };
    }

    /// The pane drawn alone across the content area, if one is.
    ///
    /// A maximised pane holds only while it keeps focus: focusing another pane
    /// (Ctrl+K arrow, a split, closing the pane) tiles the layout again rather
    /// than swapping which pane fills the screen, as VS Code's maximised group
    /// does.
    pub(crate) fn maximized_pane(&self) -> Option<PaneId> {
        self.modes
            .maximized
            .filter(|&pane| pane == self.focus_pane() && self.layout.pane_count() > 1)
    }
}

#[cfg(not(feature = "terminal"))]
impl App {
    /// A lean build has no integrated terminal; its commands say so rather than
    /// vanishing, so a keymap naming them still parses and explains itself.
    fn terminal_command(&mut self, _command: Command) {
        self.notify(
            Report::Refusal,
            NotificationKind::System,
            "this build has no integrated terminal (built without the `terminal` feature)",
        );
    }
}
