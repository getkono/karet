//! [`Command::hint_verb`]: the terse verb the status bar advertises for a
//! command, and the titles of the commands that carry a number or a panel. Split
//! out of `command.rs` to keep that file under the workspace code-line ceiling — a pure
//! relocation, no behaviour change.

use super::*;

/// The title of [`Command::FoldLevel`] at `level`.
pub(super) fn fold_level_label(level: u8) -> &'static str {
    match level {
        1 => "Fold: Fold Level 1",
        2 => "Fold: Fold Level 2",
        3 => "Fold: Fold Level 3",
        4 => "Fold: Fold Level 4",
        5 => "Fold: Fold Level 5",
        6 => "Fold: Fold Level 6",
        7 => "Fold: Fold Level 7",
        _ => "Fold: Fold Level",
    }
}

/// The title of [`Command::IndentWithSpaces`] at `size` spaces.
pub(super) fn indent_with_spaces_label(size: u8) -> &'static str {
    match size {
        1 => "Indent with 1 Space",
        2 => "Indent with 2 Spaces",
        3 => "Indent with 3 Spaces",
        4 => "Indent with 4 Spaces",
        5 => "Indent with 5 Spaces",
        6 => "Indent with 6 Spaces",
        7 => "Indent with 7 Spaces",
        8 => "Indent with 8 Spaces",
        _ => "Indent with Spaces",
    }
}

/// The title of [`Command::SelectPanel`] for `panel`.
pub(super) fn panel_label(panel: SidebarPanel) -> &'static str {
    match panel {
        SidebarPanel::Explorer => "View: Show Explorer",
        SidebarPanel::Search => "View: Show Search",
        SidebarPanel::SourceControl => "View: Show Source Control",
        SidebarPanel::Spelling => "View: Show Spelling",
        SidebarPanel::Todos => "View: Show Todos",
        SidebarPanel::Debug => "View: Show Debug",
        SidebarPanel::Problems => "View: Show Problems",
        SidebarPanel::Hierarchy => "View: Show Hierarchy",
    }
}

impl Command {
    /// The terse verb shown after the chord in the status hints bar, or `None` to
    /// omit the command entirely. `None` covers the self-evident keys — cursor and
    /// scroll motion, selection extension, and raw text editing — that need no
    /// advertising, plus positional tab juggling the palette already covers. The
    /// match is exhaustive, so a new command must declare its hints-bar treatment.
    #[must_use]
    pub fn hint_verb(self) -> Option<&'static str> {
        Some(match self {
            // Seam view. Motion within it is self-evident; the operations that
            // change what is shown are the ones worth advertising.
            Self::SeamNextRow
            | Self::SeamPrevRow
            | Self::SeamNextColumn
            | Self::SeamPrevColumn
            | Self::SeamToggleFocus => return None,
            Self::SeamEnter => "reroot",
            Self::SeamWiden => "widen",
            Self::SeamOpenSource => "open source",
            Self::SeamFocusQuery => "filter",
            Self::SeamEscape => "clear",
            Self::SeamLens1
            | Self::SeamLens2
            | Self::SeamLens3
            | Self::SeamLens4
            | Self::SeamLens5 => "lens",
            Self::SeamClearLenses => "all lenses",
            Self::ShowSeamView => "seams",
            Self::ShowSeamViewAt => "open at",
            Self::SeamConfiguration => "config",
            Self::SeamCopyIdentity => "copy id",
            Self::SeamCopyQuery => "copy query",
            Self::SeamSync => "sync",
            Self::SeamForceSync => "force re-sync",
            // Global.
            Self::Quit => "quit",
            Self::ToggleSidebar => "sidebar",
            Self::ToggleOutline => "outline",
            Self::ToggleZenMode => "zen",
            Self::ToggleMaximizePane => "maximize",
            Self::ToggleFocus => "focus",
            Self::SelectView(View::Editor) => "editor",
            Self::SelectView(View::GitHub) => "github",
            Self::SelectPanel(SidebarPanel::Explorer) => "explorer",
            Self::SelectPanel(SidebarPanel::Search) => "search",
            Self::SelectPanel(SidebarPanel::SourceControl) => "git",
            Self::SelectPanel(SidebarPanel::Spelling) => "spelling",
            Self::SelectPanel(SidebarPanel::Todos) => "todos",
            Self::SelectPanel(SidebarPanel::Debug) => "debug",
            Self::SelectPanel(SidebarPanel::Problems) => "problems",
            Self::SelectPanel(SidebarPanel::Hierarchy) => "hierarchy",
            Self::TodoScan | Self::TodoToggleGrouping => "todos",
            Self::NextProblem => "next problem",
            Self::PrevProblem => "prev problem",
            Self::ProblemsFilter => "filter",
            Self::ProblemsCycleSeverity => "severity",
            Self::ProblemsFilterAccept => "done",
            Self::ProblemsFilterCancel => "clear",
            Self::SpellingScan => "scan",
            Self::GoToDefinition => "definition",
            Self::OpenLinkAtCaret => "open link",
            Self::GoToDeclaration => "declaration",
            Self::GoToTypeDefinition => "type definition",
            Self::GoToImplementation => "implementation",
            Self::FindReferences => "references",
            Self::ShowIncomingCalls => "callers",
            Self::ShowOutgoingCalls => "callees",
            Self::ShowSupertypes => "supertypes",
            Self::ShowSubtypes => "subtypes",
            Self::HierarchyExpand => "expand",
            Self::RenameSymbol | Self::RenameSubmit => "rename",
            Self::RenameCancel => "cancel",
            Self::FormatDocument | Self::FormatSelection => "format",
            Self::StartLinkedEditing => "linked edit",
            Self::CodeActions => "quick fix",
            Self::SourceAction => "source action",
            Self::OrganizeImports => "organize imports",
            Self::FixAll => "fix all",
            Self::JumpBack => "back",
            Self::JumpForward => "forward",
            Self::OpenQuickOpen => "open",
            Self::GoToSymbolInEditor => "symbols",
            Self::GoToSymbolInWorkspace => "workspace symbols",
            Self::GoToLine => "line",
            Self::OpenRecentWorkspace => "recent",
            Self::OpenCommandPalette => "commands",
            Self::OpenFind => "find",
            Self::OpenGlobalSearch => "find in files",
            Self::CloseTab | Self::GithubClosePage => "close",
            Self::NextTab => "next tab",
            Self::PrevTab => "prev tab",
            Self::CloseOtherTabs => "close others",
            Self::CloseAllTabs => "close all",
            Self::ReopenClosedTab => "reopen",
            Self::OpenAnyway => "open anyway",
            Self::ToggleTerminal => "terminal",
            Self::NewTerminal => "new terminal",
            Self::TerminalCopy => "copy",
            Self::TerminalPaste => "paste",
            Self::TerminalScrollPageUp => "scroll up",
            Self::TerminalScrollPageDown => "scroll down",
            Self::TerminalScrollToTop => "top",
            Self::TerminalScrollToBottom => "bottom",
            Self::RunTask => "run task",
            Self::DismissNotification => "dismiss",
            Self::Copy => "copy",
            // Sidebar.
            Self::SidebarActivate => "open",
            Self::SidebarCollapse => "collapse",
            Self::SidebarToggleExpand => "expand",
            Self::SelectToggle => "select",
            Self::SelectAll => "select all",
            // Outline.
            Self::OutlineActivate => "go to",
            // Editor.
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Save => "save",
            Self::SaveWithoutFormatting => "save unformatted",
            Self::Cut => "cut",
            Self::Paste => "paste",
            Self::ToggleInlineBlame => "blame",
            Self::OpenBlameDetail => "blame detail",
            Self::ShowLoadedConfig => "settings",
            Self::SelectColorTheme => "theme",
            Self::SelectIndentation => "indentation",
            Self::DetectIndentation => "detect indentation",
            Self::IndentWithTabs => "indent with tabs",
            Self::IndentWithSpaces(_) => "indent with spaces",
            Self::ManageLanguageServers => "language servers",
            Self::CheckLanguageServerUpdates => "lsp updates",
            Self::ShowLanguageServerLog => "lsp log",
            Self::CancelLanguageServerWork => "cancel",
            Self::LanguageServerRefresh => "refresh",
            Self::LanguageServerCheckSelected => "check",
            Self::LanguageServerCheckAll => "check all",
            Self::LanguageServerPrimaryAction => "install/update",
            Self::LanguageServerRestart => "restart",
            Self::LanguageServerUninstall => "uninstall",
            Self::LanguageServerFilter => "filter",
            Self::LanguageServerUndecline => "offer again",
            Self::ToggleFold => "fold",
            Self::FoldAll => "fold all",
            Self::UnfoldAll => "unfold all",
            Self::FoldLevel(_) => "fold level",
            Self::FoldRecursively => "fold recursively",
            Self::UnfoldRecursively => "unfold recursively",
            Self::FoldAllComments => "fold comments",
            Self::FoldAllImports => "fold imports",
            Self::AddCursorNextOccurrence => "add cursor",
            Self::SelectAllOccurrences => "select all matches",
            Self::SkipOccurrence => "skip match",
            Self::UndoCaretOperation => "undo cursor",
            Self::AddCursorsToLineEnds => "cursors to line ends",
            Self::GoToBracket => "bracket",
            Self::SelectToBracket => "select bracket",
            Self::ExpandSelection => "expand",
            Self::ShrinkSelection => "shrink",
            // Diff.
            Self::ToggleDiffLayout => "layout",
            Self::NextChangedFile => "next change",
            Self::PrevChangedFile => "prev change",
            Self::OpenDiffFile => "open file",
            Self::StageHunk => "stage hunk",
            Self::UnstageHunk => "unstage hunk",
            // Source control.
            Self::ScmStage => "stage",
            Self::ScmUnstage => "unstage",
            Self::ScmToggleStage => "toggle",
            Self::ScmStageAll => "stage all",
            Self::ScmUnstageAll => "unstage all",
            Self::ScmDiscard => "discard",
            Self::ScmCommit => "commit",
            Self::ScmRefresh => "refresh",
            Self::ScmSync => "sync",
            Self::ScmMenu => "more",
            Self::ScmSwitchBranch => "switch branch",
            Self::ScmCreateBranch => "create branch",
            Self::ScmPickPullRequest => "pull requests",
            Self::ScmUndoCommit => "undo commit",
            Self::ScmStash => "stash",
            Self::ScmManageStashes => "stashes",
            Self::ScmPublish => "publish",
            Self::ScmRenameBranch => "rename branch",
            Self::ScmDeleteBranch => "delete branch",
            Self::ScmDeleteRemoteBranch => "delete remote branch",
            Self::ScmContinue => "continue",
            Self::ScmAbort => "abort",
            Self::ScmSkip => "skip",
            // Explorer.
            Self::ExplorerNewFile => "new file",
            Self::ExplorerNewFolder => "new folder",
            Self::ExplorerRename => "rename",
            Self::ExplorerRefresh => "refresh",
            Self::ExplorerCollapseAll => "collapse all",
            Self::ExplorerCopy => "copy",
            Self::ExplorerCut => "cut",
            Self::ExplorerPaste => "paste",
            Self::ExplorerDuplicate => "duplicate",
            Self::ExplorerDelete => "delete",
            Self::ExplorerCopyPath => "copy path",
            Self::ExplorerCopyRelativePath => "copy rel path",
            Self::ExplorerOpenContextMenu => "menu",
            // Modal-scoped.
            Self::OverlayAccept => "accept",
            Self::OverlayCancel => "cancel",
            Self::FindNext => "next",
            Self::FindPrev => "prev",
            Self::FindCancel => "close",
            Self::FindSubmit => "next",
            Self::FindReplaceAll => "replace all",
            Self::FindToggleReplace => "replace",
            Self::FindToggleField => "field",
            Self::FindToggleRegex => "regex",
            Self::FindToggleCase => "case",
            Self::FindToggleWord => "word",
            Self::FindTogglePreserveCase => "keep case",
            Self::FindToggleInSelection => "in selection",
            Self::FindSelectAllMatches => "select all",
            Self::CommitSubmit => "submit",
            Self::CommitCancel => "keep draft",
            Self::CommitGenerate => "generate",
            Self::CommitGenerateUndo => "undo generated",
            Self::CommitConfigureAi => "ai options",
            Self::CommitConsoleClose => "close",
            Self::CommitConsoleCancel => "cancel commit",
            // Reached from the palette, not advertised in a bar: it applies only
            // after a commit whose console has already been dismissed.
            Self::CommitConsoleShow => return None,
            Self::ExplorerEditSubmit => "confirm",
            Self::ExplorerEditCancel => "cancel",
            Self::ContextMenuAccept => "accept",
            Self::ContextMenuCancel => "cancel",
            Self::ConfirmAccept => "accept",
            Self::ConfirmCancel => "cancel",
            Self::CloseConfirmSave => "save & close",
            Self::CloseConfirmDiscard => "discard & close",
            Self::RecoverSwaps => "recover",
            Self::DiscardSwaps => "discard",
            Self::CloseConfirmCancel => "cancel",
            Self::DismissSwaps => "decide later",
            Self::ShowDependencyGraph => "deps",
            Self::ShowCommitGraph => "graph",
            Self::CommitGraphNext => "next",
            Self::CommitGraphPrev => "prev",
            Self::CommitGraphOpen => "open",
            Self::CommitGraphPanLeft => "pan-left",
            Self::CommitGraphPanRight => "pan-right",
            Self::CommitGraphMarkBase => "mark base",
            Self::CommitGraphCompare => "compare",
            Self::RevInputSubmit => "go",
            Self::RevInputCancel => "cancel",
            Self::SearchOpen => "open",
            Self::SearchBeginInput => "edit",
            Self::SearchQuit => "close",
            Self::SearchExpand => "expand",
            Self::SearchCollapse => "collapse",
            Self::SearchToggleAll => "fold all",
            Self::SearchToggleFilters => "filters",
            Self::SearchRun => "run",
            Self::SearchEndInput => "done",
            Self::SearchToggleReplace => "replace",
            Self::SearchToggleField => "field",
            Self::SearchReplaceAll => "replace all",
            Self::SearchToggleRegex => "regex",
            Self::SearchToggleCase => "case",
            Self::SearchToggleWord => "word",
            Self::MarkdownPreviewSide => "preview",
            Self::MarkdownPreviewFullPane => "full preview",
            Self::FormatMarkdownTables => "format tables",
            Self::LatexBuildPreview => "build preview",
            Self::ResizePaneLeft
            | Self::ResizePaneRight
            | Self::ResizePaneUp
            | Self::ResizePaneDown => "resize pane",
            // Self-evident motion, selection, and editing — no hint.
            Self::MoveTabLeft
            | Self::MoveTabRight
            | Self::GoToTab(_)
            | Self::CloseTabsToRight
            | Self::DismissAllNotifications
            | Self::SplitRight
            | Self::SplitDown
            | Self::FocusNextPane
            | Self::FocusPrevPane
            | Self::CopyPath
            | Self::CopyRelativePath
            | Self::RevealActiveInExplorer
            | Self::CopyRemoteFileUrl
            | Self::CopyGithubPermalink
            | Self::CopyGithubHeadLink
            | Self::OpenChangesWithPrevious
            | Self::OpenChangesWithRevision
            | Self::OpenChangesWithBranch
            | Self::SidebarUp
            | Self::SidebarDown
            | Self::OutlineUp
            | Self::OutlineDown
            | Self::OutlineCollapse
            | Self::CaretUp
            | Self::CaretDown
            | Self::CaretLeft
            | Self::CaretRight
            | Self::SelectUp
            | Self::SelectDown
            | Self::SelectLeft
            | Self::SelectRight
            | Self::CaretWordLeft
            | Self::CaretWordRight
            | Self::CaretLineStart
            | Self::CaretLineEnd
            | Self::CaretDocStart
            | Self::CaretDocEnd
            | Self::CaretPageUp
            | Self::CaretPageDown
            | Self::SelectWordLeft
            | Self::SelectWordRight
            | Self::SelectLineStart
            | Self::SelectLineEnd
            | Self::SelectDocStart
            | Self::SelectDocEnd
            | Self::SelectPageUp
            | Self::SelectPageDown
            | Self::ColumnSelectUp
            | Self::ColumnSelectDown
            | Self::ColumnSelectLeft
            | Self::ColumnSelectRight
            | Self::EditorSelectAll
            | Self::AddCursorAbove
            | Self::AddCursorBelow
            | Self::CollapseCarets
            | Self::EnterNormalMode
            | Self::ScrollUp
            | Self::ScrollDown
            | Self::PageUp
            | Self::PageDown
            | Self::Top
            | Self::Bottom
            | Self::InsertChar(_)
            | Self::TriggerCompletion
            | Self::NextInlineCompletion
            | Self::PrevInlineCompletion
            | Self::CopilotSignIn
            | Self::CopilotSignOut
            | Self::Hover
            | Self::SignatureHelp
            | Self::ToggleInlayHints
            | Self::ToggleFormatOnType
            | Self::ShowDiagnostic
            | Self::DebugStart
            | Self::DebugStop
            | Self::DebugPause
            | Self::DebugToggleBreakpoint
            | Self::DebugStepOver
            | Self::DebugStepIn
            | Self::DebugStepOut
            | Self::DebugEvaluatePrompt
            | Self::NotebookRunAll
            | Self::NotebookInterrupt
            | Self::NotebookRestartKernel
            | Self::ToggleLineComment
            | Self::ToggleBlockComment
            | Self::ToggleBold
            | Self::ToggleItalic
            | Self::ToggleStrikethrough
            | Self::ToggleInlineCode
            | Self::ToggleTaskCheckbox
            | Self::MarkdownTocCreate
            | Self::MarkdownTocUpdate
            | Self::MarkdownHeadingUp
            | Self::MarkdownHeadingDown
            | Self::MarkdownLintFixAll
            | Self::DepsRefresh
            | Self::DepsUpdate
            | Self::DepsUpdateAll
            | Self::CommitGraphMenu
            | Self::CommitGraphTag
            | Self::CommitGraphCherryPick
            | Self::CommitGraphRevert
            | Self::CommitGraphResetSoft
            | Self::CommitGraphResetMixed
            | Self::CommitGraphResetHard
            | Self::CommitGraphCheckout
            | Self::CommitGraphInteractiveRebase
            | Self::ScmFetch
            | Self::CommitToggleFileReviewed
            | Self::CommitFoldFileTree
            | Self::CommitUnfoldFileTree
            | Self::CommitGraphCopyIssueUrls
            | Self::InsertNewline
            | Self::Indent
            | Self::Outdent
            | Self::DeleteBackward
            | Self::DeleteForward
            | Self::DeleteWordBackward
            | Self::DeleteWordForward
            | Self::SelectExtendUp
            | Self::SelectExtendDown
            | Self::OverlayUp
            | Self::OverlayDown
            | Self::SearchSelectUp
            | Self::SearchSelectDown
            | Self::ContextMenuUp
            | Self::ContextMenuDown
            | Self::ConfirmUp
            | Self::ConfirmDown
            | Self::OpenCommitByHash
            | Self::ShowFileHistory
            | Self::DiffUnpushed
            | Self::DiffSinceBase
            | Self::LanguageServerUp
            | Self::LanguageServerDown => return None,
        })
    }
}
