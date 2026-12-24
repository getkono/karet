use super::*;

/// A message emitted by the backend to the presentation layer. When it answers a
/// [`Command`], it is delivered with that command's [`RequestId`].
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[non_exhaustive]
pub enum Event {
    /// A document was opened at the given version.
    Opened {
        /// The opened document.
        doc: DocumentId,
        /// Its initial version.
        version: u64,
    },
    /// A live configuration or EditorConfig change altered one document's behavior.
    DocumentSettingsChanged {
        /// The affected document.
        doc: DocumentId,
        /// The newly resolved behavior.
        settings: DocumentSettings,
    },
    /// A change was applied, producing a new version.
    Applied {
        /// The document.
        doc: DocumentId,
        /// The resulting version.
        version: u64,
    },
    /// A document was saved.
    Saved {
        /// The saved document.
        doc: DocumentId,
    },
    /// A document path was retargeted after a filesystem rename/move.
    Retargeted {
        /// The retargeted document.
        doc: DocumentId,
        /// The document's new file path.
        path: PathBuf,
    },
    /// A document was closed.
    Closed {
        /// The closed document.
        doc: DocumentId,
    },
    /// A clean document was reloaded from disk after an external change. The new
    /// content arrives on the snapshot stream; this event carries the new version.
    Reloaded {
        /// The reloaded document.
        doc: DocumentId,
        /// The version after reloading.
        version: u64,
    },
    /// A document changed on disk while it had unsaved edits. The client should
    /// prompt the user (keep mine / reload theirs / view diff).
    ExternalConflict {
        /// The document with the conflict.
        doc: DocumentId,
    },
    /// An `OpenDocument` failed because the file's contents are not valid UTF-8.
    /// No document is registered for `path` — full non-UTF-8 editing isn't
    /// supported, so the client should fall back to a read-only view instead of
    /// leaving the tab's document unset forever.
    NotUtf8 {
        /// The path that could not be opened as text.
        path: PathBuf,
    },
    /// A debounced filesystem change was observed (see `karet-watch`). Distinct
    /// from the specific `Reloaded`/`VcsStatus`/`VcsLog` reactions the backend
    /// already performs on the same event — this tells the client something on
    /// disk changed so it can refresh anything else it derives from the
    /// workspace (e.g. re-run a live workspace search).
    FsChanged {
        /// The affected paths, as reported by the debounced watcher.
        paths: Vec<PathBuf>,
    },
    /// The watched configuration changed and a new in-memory snapshot is active.
    ConfigChanged {
        /// The merged settings, diagnostics, and provenance now used by the session.
        report: Box<LoadedConfig>,
    },
    /// One of the client's keymap files
    /// ([`SessionConfig::keymap_paths`](crate::SessionConfig::keymap_paths))
    /// was created, changed, or removed. The session does not parse keymaps; the
    /// client reloads its bindings. Emitted once per debounced watcher event.
    KeymapChanged {
        /// The keymap paths the burst touched.
        paths: Vec<PathBuf>,
    },
    /// New diagnostics were published for a document.
    DiagnosticsPublished {
        /// The document.
        doc: DocumentId,
        /// The full diagnostic set for the document.
        diagnostics: Vec<Diagnostic>,
    },
    /// An external LaTeX build finished, successfully or otherwise.
    LatexBuildFinished {
        /// The editable document that initiated the build.
        doc: DocumentId,
        /// The resolved root TeX file (after `% !TeX root = …` discovery).
        root: PathBuf,
        /// Generated PDF path when the compiler succeeded and produced it.
        pdf: Option<PathBuf>,
        /// Compiler diagnostics anchored to source lines.
        diagnostics: Vec<Diagnostic>,
        /// A concise failure explanation, absent on success.
        error: Option<String>,
    },
    /// Resolved document symbols.
    Symbols {
        /// The document.
        doc: DocumentId,
        /// The symbols.
        symbols: Vec<Symbol>,
    },
    /// Completion results answering a [`LspCommand::Completion`]. Delivered with the
    /// originating command's [`RequestId`]; `doc` and `version` echo the request's
    /// target so the client can drop sets that are stale by the time they arrive
    /// (document switched, or edited past `version`).
    Completions {
        /// The document the completions are for.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
        /// The completion items, with every range -- edit, replace range,
        /// additional edits -- in buffer (UTF-32) columns.
        items: Vec<CompletionItem>,
        /// Whether the server left candidates out: narrowing the typed prefix
        /// should re-issue [`LspCommand::Completion`] with
        /// [`CompletionTrigger::Incomplete`] rather than only filter `items`.
        incomplete: bool,
        /// The answering server's trigger and commit characters; empty when
        /// no server answered.
        options: CompletionOptions,
    },
    /// The answer to a [`LspCommand::ResolveCompletion`]: what the server filled
    /// in for the item, every range in buffer (UTF-32) columns, for the client
    /// to fold into the item it holds with
    /// [`CompletionItem::adopt_resolved`]. `None` when there was nothing to
    /// resolve or no server resolved it: the item is as full as it gets.
    CompletionResolved {
        /// The document the item completes in.
        doc: DocumentId,
        /// What the server filled in, if anything.
        resolved: Option<CompletionItem>,
    },
    /// Inlay hints answering a [`LspCommand::InlayHints`].
    ///
    /// `version` echoes the request's target so a client can drop a set the
    /// buffer has already been edited past -- a hint positioned against stale
    /// text would annotate the wrong column.
    InlayHints {
        /// The document the hints are for.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
        /// The hints, positioned in buffer (UTF-32) columns. A label part's
        /// location is in buffer columns when its file is open, and in the
        /// server's UTF-16 columns otherwise: a hint list is not worth a
        /// disk read per named file. [`Event::InlayHintResolved`] converts
        /// every location.
        hints: Vec<InlayHint>,
    },
    /// Ghost text one server proposes, answering a
    /// [`LspCommand::InlineCompletion`]; never empty.
    ///
    /// Items are positioned against the text at `version`, but the user may
    /// have typed on since: [`InlineCompletionItem::ghost`] re-reads an item
    /// against the line as it is now and the caret it was asked at, and keeps
    /// it only while what was typed is a prefix of what it proposes.
    InlineCompletions {
        /// The document the items are for.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
        /// The server that proposed them, which an accept is sent back to
        /// ([`LspCommand::AcceptInlineCompletion`]).
        server: LanguageServerId,
        /// The items, ranges in buffer (UTF-32) columns, in the server's
        /// order.
        items: Vec<InlineCompletionItem>,
    },
    /// What came of a [`LanguageServerCommand::SignIn`] or
    /// [`LanguageServerCommand::SignOut`].
    LanguageServerAccount {
        /// The server asked, as the command named it.
        server: LanguageServerId,
        /// What came of it.
        outcome: AccountOutcome,
    },
    /// A [`LspCommand::InlayHints`] went unanswered: the server failed or timed
    /// out on it, a newer request replaced it, or the server went away.
    ///
    /// Not an empty [`Event::InlayHints`]: nothing was learned about the
    /// document, so a client should keep the hints it already shows and ask
    /// again later rather than treat the range as having none.
    InlayHintsFailed {
        /// The document the request was for.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
    },
    /// Code lenses answering a [`LspCommand::CodeLenses`].
    ///
    /// `version` echoes the request's target so a client can drop a set the
    /// buffer has already been edited past. Empty when no server serves the
    /// document or it offers no lenses.
    CodeLenses {
        /// The document the lenses are for.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
        /// Every lens in the document, ranges in buffer (UTF-32) columns.
        /// Those on the requested lines are resolved where the server could
        /// resolve them; a lens with no title is not one to show.
        lenses: Vec<CodeLens>,
    },
    /// A [`LspCommand::CodeLenses`] went unanswered: the server failed or timed
    /// out on it, a newer request replaced it, or the server went away.
    ///
    /// Not an empty [`Event::CodeLenses`]: nothing was learned about the
    /// document, so a client should keep the lenses it shows and ask again
    /// later.
    CodeLensesFailed {
        /// The document the request was for.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
    },
    /// Links and colours answering a [`LspCommand::LinksAndColors`], ranges in
    /// buffer (UTF-32) columns.
    ///
    /// `version` echoes the request's target so a client can drop a set the
    /// buffer has already been edited past. Each half is `None` when nothing
    /// was learned about it -- the server failed or timed out, a newer
    /// request replaced this one, the server went away, or the text changed
    /// while it was asked -- so a client keeps what it shows for that half and
    /// asks again later; it is empty when no server serves the document or
    /// the server offers none.
    LinksAndColors {
        /// The document they are for.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
        /// Every link in the document. One without a target is resolved
        /// through [`LspCommand::ResolveDocumentLink`] when it is followed.
        links: Option<Vec<DocumentLink>>,
        /// Every colour the document spells.
        colors: Option<Vec<DocumentColor>>,
    },
    /// The answer to a [`LspCommand::ResolveDocumentLink`]: the link with its
    /// target filled in, its range as it was asked, or why it has none.
    DocumentLinkResolved {
        /// The document the link was listed for.
        doc: DocumentId,
        /// The resolved link, or why the server gave it no target.
        result: Result<DocumentLink, String>,
    },
    /// The answer to a [`LspCommand::ResolveInlayHint`]: the hint with whatever
    /// the server filled in, or unchanged when it filled in nothing.
    ///
    /// Its position is the one the command carried, and its label parts'
    /// locations are in their own files' buffer (UTF-32) columns.
    InlayHintResolved {
        /// The document the hint annotates.
        doc: DocumentId,
        /// The resolved hint.
        hint: InlayHint,
    },
    /// A language server said every inlay hint it answered may be stale
    /// (`workspace/inlayHint/refresh`), so a client should drop what it
    /// holds as covered and re-issue [`LspCommand::InlayHints`] for what it
    /// shows.
    ///
    /// Unsolicited, and about the server rather than one document: an edit
    /// in one file changes the hints the server computed for others -- a
    /// function's return type is shown at every call site that binds it.
    /// The server has already been answered.
    InlayHintsRefresh {
        /// The provider that asked.
        server: LanguageServerId,
    },
    /// An open document needs a managed server that is not installed.
    ///
    /// This event is local-only: emitting it performs no metadata request or
    /// other network traffic.
    LanguageServerInstallRequired {
        /// Missing provider.
        server: LanguageServerId,
        /// The language whose document wanted it.
        language: String,
        /// Whether this provider is enabled for that language. A disabled one
        /// has to be turned on as well as installed, which is a different
        /// question than installing an enabled provider that is simply absent.
        enabled: bool,
    },
    /// An open document needs a provider karet cannot install for the user.
    ///
    /// Distinct from [`Event::LanguageServerInstallRequired`] so a client never
    /// has to read a message to tell an offer from an explanation. Offering to
    /// install these providers produced a prompt whose install always failed.
    /// Emitting this performs no network traffic.
    LanguageServerManualInstallRequired {
        /// The provider the user must supply.
        server: LanguageServerId,
        /// The executable karet looked for on `PATH` and in the project.
        command: String,
        /// Why karet will not install it — a toolchain requirement, a missing
        /// publisher-verified artifact, or an unrecognized provider id.
        reason: String,
    },
    /// Local managed-language-server status, answering
    /// [`LanguageServerCommand::Status`].
    ///
    /// Only ever an answer. A client may treat the request it is tagged with as
    /// settled, and may replace its cached rows wholesale.
    LanguageServerStatus {
        /// One row per built-in provider.
        servers: Vec<LanguageServerStatus>,
    },
    /// The inventory a client last asked for no longer describes this session:
    /// re-issue [`LanguageServerCommand::Status`] to get a current one.
    ///
    /// Emitted when a provider is retired, and after whatever replaces it has
    /// started, so the answer to the re-query describes the settled state rather
    /// than the moment in the middle.
    ///
    /// A signal rather than a pushed snapshot, deliberately. `open_documents`
    /// has no event of its own, so a client patching rows field by field is
    /// always one fact behind and ends up offering a Restart for a process that
    /// is gone. Pushing the whole inventory instead would fix that but overload
    /// [`Event::LanguageServerStatus`] into both an answer and an unsolicited
    /// push -- two meanings a client must tell apart by whether a request id is
    /// attached, which is exactly the distinction one already got wrong. The
    /// session says only *what it knows*: that the client's copy is stale. What
    /// to do about it is the client's, and building the inventory is not cheap
    /// enough to spend on clients that are not showing it.
    LanguageServerInventoryStale,
    /// Exact changes discovered by an explicitly requested update check.
    LanguageServerUpdatePlan {
        /// Opaque plan required to approve these exact versions.
        plan: LanguageServerPlanId,
        /// Proposed provider changes.
        changes: Vec<LanguageServerChange>,
    },
    /// Progress for an explicitly approved managed-server operation.
    LanguageServerProgress {
        /// Provider being installed or updated.
        server: LanguageServerId,
        /// Bytes received so far.
        downloaded: u64,
        /// Expected bytes, when upstream supplied a size.
        total: Option<u64>,
    },
    /// A running language server reported progress on its work (see
    /// [`LanguageServerWork`] for the lifecycle).
    LanguageServerWork {
        /// The report.
        work: LanguageServerWork,
    },
    /// A running language server asked the user to choose an action
    /// (`window/showMessageRequest`). Answer with
    /// [`LanguageServerCommand::AnswerMessage`]; until then the server waits.
    LanguageServerMessageRequest {
        /// The question, for the answer to name.
        request: LanguageServerMessageId,
        /// The provider asking.
        server: LanguageServerId,
        /// How urgent the server says it is.
        severity: Severity,
        /// The question, reduced to one short printable line: control and
        /// invisible formatting characters become spaces, whitespace runs
        /// collapse, and long text is capped.
        message: String,
        /// The actions offered, in the server's order, each reduced the same
        /// way.
        actions: Vec<String>,
    },
    /// One provider's log, answering [`LanguageServerCommand::Log`]: the most
    /// recent entries this session kept, oldest first.
    LanguageServerLog {
        /// The provider.
        server: LanguageServerId,
        /// Its entries, across every root it runs at.
        entries: Vec<LanguageServerLogEntry>,
    },
    /// A managed provider was atomically installed or updated.
    LanguageServerChanged {
        /// Changed provider.
        server: LanguageServerId,
        /// Newly active version.
        version: String,
        /// Whether processes using an older version still need a user-approved restart.
        restart_required: bool,
    },
    /// A managed provider was deactivated for future resolution.
    LanguageServerRemoved {
        /// Provider that was deactivated.
        server: LanguageServerId,
        /// Whether its immutable payload remains until shared brokers release it.
        cleanup_pending: bool,
    },
    /// A repository-scoped provider changed lifecycle state in this session.
    LanguageServerRuntimeChanged {
        /// Provider whose connection changed.
        server: LanguageServerId,
        /// Repository root owned by the connection.
        root: PathBuf,
        /// New lifecycle state.
        state: LanguageServerRuntimeState,
        /// Most recent concise failure, when applicable.
        error: Option<String>,
    },
    /// The language server serving a request does not offer what it asked
    /// for, so the request was never issued.
    ///
    /// A fact about the provider, not a failure: the server is healthy, and
    /// this is kept out of its failure record. Delivered with the request's
    /// [`RequestId`], *before* the request's own (empty) answer, so a client
    /// can say "this server does not support X" instead of "nothing found".
    ///
    /// Emitted only for requests a user asks for by hand --
    /// [`LspCommand::Hover`], [`LspCommand::Definition`], [`LspCommand::FindLocations`], [`LspCommand::Rename`],
    /// [`LspCommand::WorkspaceSymbols`], [`LspCommand::Format`], and a
    /// [`LspCommand::SignatureHelp`] marked `manual`. Background requests (inlay
    /// hints, typed signature help,
    /// completion, document symbols, format-on-save) are refused silently: a
    /// notice nobody asked for, repeated on every keystroke or save, is noise.
    FeatureUnsupported {
        /// The provider that was asked.
        server: LanguageServerId,
        /// What it does not offer.
        feature: ServerFeature,
    },
    /// Hover result answering a [`LspCommand::Hover`].
    HoverResult {
        /// The hover, if any.
        hover: Option<Hover>,
    },
    /// Signature help answering a [`LspCommand::SignatureHelp`].
    ///
    /// Delivered whatever the document did since it was asked: signature help
    /// carries no positions to go stale, and a typist who follows `(` with an
    /// argument before the server answers still wants the hint.
    SignatureHelp {
        /// The document the request was made in.
        doc: DocumentId,
        /// The signatures of the enclosing call; `None` when there is none, or
        /// no server could answer.
        help: Option<SignatureHelp>,
        /// The answering server's trigger and retrigger characters; empty when
        /// no server answered.
        options: SignatureHelpOptions,
    },
    /// Selection ranges answering a [`LspCommand::SelectionRanges`].
    SelectionRanges {
        /// The document the request was made in.
        doc: DocumentId,
        /// The document version the request was made against. When the
        /// document has changed since, every chain is empty: the server's
        /// ranges describe text that is no longer there.
        version: u64,
        /// One chain per requested position, in the order asked, each
        /// innermost first, in buffer columns. A chain is empty where the
        /// server had none, and every chain is empty when no server answered.
        chains: Vec<Vec<Range>>,
    },
    /// Document highlights answering a [`LspCommand::DocumentHighlights`].
    DocumentHighlights {
        /// The document the request was made in.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
        /// The occurrences of the symbol, in the server's order, in buffer
        /// columns; empty when the server found none. `None` when no server
        /// answered, or the document changed before the answer arrived, so
        /// the server's ranges describe text that is no longer there.
        highlights: Option<Vec<karet_core::DocumentHighlight>>,
    },
    /// Linked ranges answering a [`LspCommand::LinkedEditingRanges`].
    LinkedEditingRanges {
        /// The document the request was made in.
        doc: DocumentId,
        /// The document version the request was made against.
        version: u64,
        /// The linked ranges, in the server's order, in buffer columns, the
        /// caret's among them. `None` when no server answered, it has none
        /// there, or the document changed before the answer arrived.
        ranges: Option<Vec<Range>>,
    },
    /// On-type formatting edits answering a [`LspCommand::FormatOnType`].
    OnTypeFormatting {
        /// The document the request was made in.
        doc: DocumentId,
        /// The document version the request was made against; the edits
        /// apply to that text only, so a client whose text has moved on
        /// drops them.
        version: u64,
        /// The server's edits, in buffer columns; empty when it had none,
        /// does not format on the character, could not be asked, or the
        /// document changed before the answer arrived.
        edits: Vec<karet_core::TextEdit>,
        /// Every character the server formats on, so the client need offer
        /// only those: empty when it formats on none (does not offer on-type
        /// formatting), so the client need offer nothing more, and `None`
        /// when no server could be asked, so nothing is known yet.
        triggers: Option<Vec<char>>,
    },
    /// Definition locations answering a [`LspCommand::Definition`].
    Definitions {
        /// The resolved locations.
        locations: Vec<Location>,
    },
    /// Locations answering a [`LspCommand::FindLocations`], in server order and
    /// in buffer columns.
    Locations {
        /// What was asked for.
        kind: LocationKind,
        /// The resolved locations; empty when there are none, or no server to ask.
        locations: Vec<Location>,
    },
    /// Hierarchy items answering a [`LspCommand::PrepareHierarchy`] (the roots)
    /// or a [`LspCommand::ExpandHierarchy`] (one level), in server order and in
    /// buffer columns.
    Hierarchy {
        /// Which way the hierarchy was asked to grow.
        direction: HierarchyDirection,
        /// The items; empty when there are none, or no server to ask.
        items: Vec<HierarchyItem>,
    },
    /// Workspace symbols answering a [`LspCommand::WorkspaceSymbols`] query.
    WorkspaceSymbols {
        /// Matching symbols from the active repository servers, each with the
        /// file it is in. A range into a file open in this session is in
        /// buffer columns; one into a file that is not open keeps the server's
        /// columns, which differ only where an astral-plane character precedes
        /// it on its line (the line is always right).
        symbols: Vec<WorkspaceSymbol>,
    },
    /// A workspace edit was applied, or refused.
    ///
    /// Answers [`LspCommand::Rename`] and [`WorkspaceCommand::ApplyEdit`] with
    /// their [`RequestId`], and arrives unrequested (no id) when a language
    /// server applied one of its own (`workspace/applyEdit`). The changed text
    /// itself arrives on the snapshot stream like any other edit.
    WorkspaceEdit {
        /// What changed, what was opened to change it, and the outcome.
        applied: AppliedWorkspaceEdit,
    },
    /// Answers [`LspCommand::PrepareRename`].
    RenamePrepared {
        /// The document asked about.
        doc: DocumentId,
        /// The document version the answer is for.
        version: u64,
        /// What to rename, or `None` when nothing at the position can be.
        target: Option<RenameTarget>,
        /// Why nothing can be renamed there, when `target` is `None` and the
        /// language server (or the lack of one) gave a reason.
        reason: Option<String>,
    },
    /// Answers [`LspCommand::CodeActions`].
    CodeActions {
        /// The document asked about.
        doc: DocumentId,
        /// The document version the actions were computed against; run one
        /// with [`LspCommand::ApplyCodeAction`] at this version.
        version: u64,
        /// The actions, in the server's order; edits in buffer columns.
        /// Disabled ones are included with their reason.
        actions: Vec<CodeAction>,
        /// Why there are none, when the server could not be asked or refused
        /// (no server, one that does not offer code actions, an error).
        reason: Option<String>,
    },
    /// One streamed batch of a workspace search, answering [`WorkspaceCommand::Search`].
    ///
    /// Batches arrive as the walk proceeds so a client fills its list
    /// incrementally rather than waiting for the whole tree; `files_scanned` and
    /// `matches_found` are cumulative across the search.
    SearchProgress {
        /// The matching files found since the previous batch.
        hits: Vec<crate::api::SearchHit>,
        /// How many files the walk has visited so far.
        files_scanned: usize,
        /// How many matches have been found so far.
        matches_found: usize,
    },
    /// A workspace search reached a terminal state. Exactly one arrives per
    /// [`WorkspaceCommand::Search`], including one that was superseded before it started.
    SearchFinished {
        /// How many files the walk visited in total.
        files_scanned: usize,
        /// The total match count across every visited file.
        matches_found: usize,
        /// The walk stopped at a file or match limit; more matches exist.
        truncated: bool,
        /// The walk stopped early — a [`Command::Cancel`], or a newer search
        /// superseding this one on the worker's queue.
        cancelled: bool,
        /// Why no usable walk ran: an invalid regex, or an invalid glob. `None`
        /// on every ordinary outcome, "no matches" included.
        error: Option<String>,
    },
    /// One streamed batch of a workspace spelling scan, answering
    /// [`WorkspaceCommand::ScanSpelling`]. Batches arrive as the walk progresses so
    /// a client can fill a list incrementally rather than waiting for the whole
    /// workspace; `files_scanned` is cumulative across the scan.
    SpellingScanProgress {
        /// The misspellings found since the previous batch.
        hits: Vec<SpellingHit>,
        /// How many files the scan has visited so far.
        files_scanned: usize,
    },
    /// The dependency-freshness hints for one open manifest (unsolicited;
    /// re-emitted as the buffer changes, tagged with the checked version so
    /// stale answers are droppable).
    ManifestHints {
        /// The manifest document.
        doc: DocumentId,
        /// The buffer version the check ran against.
        version: u64,
        /// Per-dependency hints, in line order.
        hints: Vec<ManifestHint>,
    },
    /// Today's WakaTime coding-time text for the status bar (unsolicited;
    /// only emitted while `wakatime.enabled` is set and a key is configured).
    WakatimeStatus {
        /// e.g. `"2 hrs 15 mins"`.
        text: String,
    },
    /// A batch of workspace codetag-scan results (see
    /// [`WorkspaceCommand::ScanTodos`]); `files_scanned` is cumulative.
    TodoScanProgress {
        /// The codetags found since the previous batch.
        hits: Vec<TodoHit>,
        /// How many files the scan has visited so far.
        files_scanned: usize,
    },
    /// The workspace codetag scan ended (complete, truncated, or cancelled).
    TodoScanFinished {
        /// Total files visited.
        files_scanned: usize,
        /// Whether the hit limit cut the scan short.
        truncated: bool,
        /// Whether [`Command::Cancel`] stopped it.
        cancelled: bool,
    },
    /// One open document's complete spelling layer, emitted whenever it changes.
    ///
    /// Unsolicited: it carries no request id, because it describes the document
    /// rather than answering a scan. A client holding workspace scan results
    /// should replace everything it has for `path` with these hits — the document
    /// is the authority for a file that is open, and this is what keeps a results
    /// list from claiming a misspelling the editor is not underlining.
    SpellingUpdated {
        /// The document's path.
        path: PathBuf,
        /// Every misspelling in it now; empty when the file is clean or is no
        /// longer being checked at all.
        hits: Vec<SpellingHit>,
    },
    /// A workspace spelling scan reached a terminal state, answering
    /// [`WorkspaceCommand::ScanSpelling`]. Exactly one arrives per scan.
    SpellingScanFinished {
        /// How many files the scan visited in total.
        files_scanned: usize,
        /// The scan stopped at its result limit; more misspellings exist.
        truncated: bool,
        /// The scan stopped early because of a [`Command::Cancel`].
        cancelled: bool,
    },
    /// A workspace replace-all finished, answering [`WorkspaceCommand::ReplaceAll`].
    SearchReplaced {
        /// The number of files written.
        files_changed: usize,
        /// The total number of replacements applied (in the files written).
        replacements: usize,
        /// The files that had matches but could not be written back, left as
        /// they were. Empty when every write succeeded.
        failures: Vec<karet_search::WriteFailure>,
        /// Why the replace stopped before visiting every root: an invalid regex,
        /// an invalid glob, or no search worker to run it on. `None` on every
        /// ordinary outcome, "nothing matched" included.
        error: Option<String>,
    },
    /// A package's seams were indexed, answering [`SeamCommand::Index`],
    /// [`SeamCommand::Reindex`], or [`SeamCommand::SetConfiguration`].
    ///
    /// Carries the whole flattened tree rather than a page of it: the presentation layer
    /// holds a copy so navigation, lens toggles, and rerooting are answered locally,
    /// which is the only way a cascading navigator stays responsive.
    SeamIndexed {
        /// What the index amounts to, for the header and the empty states.
        summary: SeamSummary,
        /// Every node, flattened.
        nodes: Vec<SeamNodeView>,
    },
    /// One package's seams are in, part-way through a [`SeamCommand::Index`].
    ///
    /// Packages are read concurrently and reported as each finishes, so a repository's
    /// first rows appear long before its last crate is parsed. Arrival order is completion
    /// order, not discovery order — the view keys nodes by identity, so it merges these in
    /// whatever order they land.
    ///
    /// Each package is *final* when it is sent: rollups and configuration membership are
    /// already resolved, and nothing later revises it. A package root is a subtree root,
    /// which is what makes that true.
    SeamPackageIndexed {
        /// Where this package sits in discovery order.
        ///
        /// Carried because arrival order is completion order: without it the view's first
        /// column — the package list — would be ordered by whichever core finished first,
        /// and would come out differently on every sync.
        order: usize,
        /// The package's own root identity, so a re-sync replaces rather than duplicates.
        root: String,
        /// Every node in this package, flattened, parents before children.
        nodes: Vec<SeamNodeView>,
        /// Modules in this package whose text could not be found.
        unresolved_modules: Vec<(String, Vec<PathBuf>)>,
    },
    /// An index is complete, closing a [`SeamCommand::Index`].
    ///
    /// Exactly one arrives per request, after every [`Event::SeamPackageIndexed`] for it.
    SeamIndexFinished {
        /// What the finished index amounts to, for the header and the empty states.
        summary: SeamSummary,
        /// How many files had to be parsed rather than replayed from the stored index.
        ///
        /// Zero means every file was unchanged since the last sync. This is what lets the
        /// view say whether a sync did anything.
        parsed: usize,
        /// How many source files the sync covered in total.
        ///
        /// The files the walk actually read or replayed — not the index's whole file
        /// table, which also holds each package's manifest as an anchor.
        files: usize,
    },
    /// A package could not be indexed, answering [`SeamCommand::Index`].
    SeamIndexFailed {
        /// Why, phrased for the reader.
        message: String,
    },
    /// A seam query was evaluated, answering [`SeamCommand::Query`].
    SeamQueryResult {
        /// The matching node identities.
        nodes: Vec<String>,
        /// The configuration the query asked to be evaluated under, if it named one.
        configuration: Option<String>,
        /// The parse failure, when the query did not parse.
        ///
        /// Present *instead of* results rather than alongside empty ones, so an
        /// unreadable query is never mistaken for a query that matched nothing.
        error: Option<SeamQueryError>,
    },
    /// One seam node's edges, answering [`SeamCommand::Node`].
    SeamNodeDetail {
        /// The node the detail belongs to.
        node: String,
        /// Its edges, in both directions.
        edges: Vec<SeamEdgeView>,
        /// Its call measures under the active configuration, when it is a function the
        /// configuration includes.
        metrics: Option<crate::api::SeamCallMetricsView>,
        /// Its source lines with context, or a reader-facing reason there are none.
        ///
        /// Carried by the same event as the edges rather than by a second round trip:
        /// both answer "is pressing Enter worth it", both are invalidated by the same
        /// move of the selection, and splitting them would let the pane show one node's
        /// source beneath another node's relations.
        preview: Result<SeamPreview, String>,
    },
    /// The markdownlint autofixes were applied, answering
    /// [`DocumentCommand::FixMarkdownLint`].
    MarkdownLintFixed {
        /// The document that was fixed.
        doc: DocumentId,
        /// How many lint issues were fixed; `0` when none was fixable and the
        /// document is unchanged.
        fixed: usize,
    },
    /// A dictionary word was persisted, answering [`WorkspaceCommand::AddDictionaryWord`].
    DictionaryWordAdded {
        /// The accepted word.
        word: String,
        /// The settings file that received it.
        path: PathBuf,
    },
    /// Adding a project dictionary word needs explicit confirmation because the
    /// project settings tree does not exist yet.
    ProjectSettingsCreationRequired {
        /// The word awaiting the confirmed write.
        word: String,
        /// The settings file that would be created.
        path: PathBuf,
    },
    /// Repository/remote facts answering [`VcsCommand::RemoteFacts`].
    RemoteFacts {
        /// The file the facts describe.
        path: PathBuf,
        /// The facts, or a user-facing reason they are unavailable (outside a
        /// repository, no origin remote, outside the worktree).
        facts: Result<RemoteFacts, String>,
    },
    /// One status entry's displayable diff, answering [`VcsCommand::PrepareChange`].
    ChangePrepared {
        /// The changed file's path, as requested.
        path: PathBuf,
        /// Which section was requested (`true` = staged).
        staged: bool,
        /// The prepared diff, or a user-facing reason it is unavailable (e.g.
        /// the entry no longer exists in that section).
        result: Result<Box<PreparedChange>, String>,
    },
    /// A document converted to markdown, answering [`DocumentCommand::Convert`].
    DocumentConverted {
        /// The converted document's path, as requested.
        path: PathBuf,
        /// The markdown text, or a user-facing reason conversion failed.
        markdown: Result<String, String>,
        /// The file's length in bytes (0 when it cannot be read), so a client
        /// can describe a file that did not convert.
        #[serde(default)]
        len: u64,
    },
    /// An ad-hoc prepared diff, answering [`VcsCommand::PrepareDiff`] or
    /// [`VcsCommand::DiffWithRev`].
    DiffPrepared {
        /// The path the diff describes, as requested.
        path: PathBuf,
        /// The prepared diff, or a user-facing reason it is unavailable (e.g.
        /// the file does not exist at the requested revision).
        result: Result<Box<PreparedChange>, String>,
    },
    /// Progress on a long-running operation.
    Progress {
        /// A human-readable status message.
        message: String,
        /// Percent complete (0–100), if known.
        percent: Option<u8>,
    },
    /// A condition the client should surface to the user (an error, a warning, or
    /// an out-of-band informational message). Distinct from [`Progress`](Self::Progress),
    /// which is for genuine long-running progress.
    Notification {
        /// How prominently to surface it.
        severity: Severity,
        /// The originating subsystem.
        kind: NotificationKind,
        /// A human-readable message.
        message: String,
    },
    /// The current source-control status: the staged (`HEAD`↔index) and working
    /// (index↔worktree, plus untracked and conflicted) change sets.
    VcsStatus {
        /// The staged changes (identity and line counts; no contents).
        staged: Vec<ChangeSummary>,
        /// The working-tree changes (unstaged, untracked, conflicted).
        working: Vec<ChangeSummary>,
    },
    /// The read-only committed sides of an unresolved merge conflict.
    MergeConflictReady {
        /// The path requested by [`VcsCommand::MergeConflict`].
        path: PathBuf,
        /// The current branch's text (Git index stage 2).
        current: String,
        /// The incoming branch's text (Git index stage 3).
        incoming: String,
    },
    /// Branch, remote, operation, and stash state for Source Control.
    RepositorySnapshot {
        /// Complete snapshot captured after a read or successful action.
        snapshot: Box<RepositorySnapshot>,
    },
    /// Compact synchronization and line-change status for a nested repository.
    NestedRepositoryStatus {
        /// Exact nested repository worktree directory.
        path: PathBuf,
        /// Current divergence and uncommitted line counts.
        summary: RepositorySummary,
    },
    /// A repository action was accepted by the serialized worker.
    VcsOperationStarted {
        /// Accepted action.
        action: VcsAction,
    },
    /// A repository action finished successfully or failed.
    VcsOperationFinished {
        /// Completed action.
        action: VcsAction,
        /// Structured success result; absent when `error` is present.
        outcome: Option<VcsOutcome>,
        /// Human-readable failure, if the action failed.
        error: Option<String>,
    },
    /// Current-buffer blame, safe to discard when document/version/cursor changed.
    BlameResult {
        /// Attributed document.
        doc: DocumentId,
        /// Buffer version used for mapping.
        version: u64,
        /// Cursor line used for the request.
        line: u32,
        /// Attribution for the requested line; `Ok(None)` when the file has no
        /// committed history available, the document is unknown, or the
        /// buffer has moved past `version`; `Err` with a user-facing reason
        /// when the repository could not be read. A failure is never also
        /// raised as a notification: blame runs on every cursor move, so a
        /// persistent failure would raise one per move.
        attribution: Result<Option<BlameAttribution>, String>,
    },
    /// A document's uncommitted lines against `HEAD`, answering
    /// [`VcsCommand::LineChanges`].
    LineChanges {
        /// The marked document.
        doc: DocumentId,
        /// The buffer version that was compared.
        version: u64,
        /// One [`DecorationKind::ChangeMarker`](karet_core::DecorationKind::ChangeMarker)
        /// per changed run, colored by
        /// [`GutterAdded`](karet_core::ThemeRole::GutterAdded),
        /// [`GutterModified`](karet_core::ThemeRole::GutterModified), or
        /// [`GutterDeleted`](karet_core::ThemeRole::GutterDeleted). Empty when the
        /// file is unchanged or has no committed version to compare.
        markers: Vec<karet_core::Decoration>,
    },
    /// Console output from a commit that is still running, in arrival order.
    ///
    /// Emitted repeatedly between [`VcsCommand::Commit`] and its outcome, batched so
    /// a chatty hook does not cost one event per line. A commit with no hooks
    /// emits at most git's own summary, so a client that opens a console on the
    /// first of these never opens one for an ordinary commit.
    ///
    /// [`CommitOutputLine::stream`](karet_vcs::CommitOutputLine) is not a
    /// severity: git routes a hook's own stdout to its stderr, so painting that
    /// stream as an error paints every successful hook red.
    CommitOutput {
        /// The lines produced since the last batch.
        lines: Vec<karet_vcs::CommitOutputLine>,
    },
    /// A commit was created.
    Committed {
        /// The new commit's hex object id.
        oid: String,
    },
    /// A commit was stopped by [`Command::Cancel`] before it created anything.
    ///
    /// A cancellation that arrives too late to prevent a commit reports
    /// [`Committed`](Self::Committed) instead: what happened outranks what was
    /// asked for. The client keeps the draft message either way — a cancelled
    /// commit is one the user still means to make.
    CommitCancelled,
    /// A commit message was generated from the staged diff, answering
    /// [`VcsCommand::GenerateCommitMessage`]. The client fills its commit input with it.
    CommitMessageGenerated {
        /// The generated commit message.
        message: String,
    },
    /// Generating a commit message did not produce one, answering
    /// [`VcsCommand::GenerateCommitMessage`].
    ///
    /// Covers every non-success outcome the client should show — nothing
    /// staged, generation unavailable or disabled, the agent failing or timing
    /// out. It is paired with the request that asked, so a client can render it
    /// against the commit input rather than as a detached notification. A
    /// cancelled request is silent: it emits nothing.
    CommitMessageFailed {
        /// Why no message was produced, phrased for display.
        message: String,
    },
    /// Whether AI commit-message generation can run, and with what.
    ///
    /// Pushed at startup, whenever settings reload, and in answer to
    /// [`VcsCommand::ProbeAiCommit`] — so a client can show a resolved,
    /// verified configuration before the user asks for a generation.
    AiCommitAvailability {
        /// The resolved configuration and per-agent probe results.
        status: Box<crate::api::AiCommitAvailability>,
    },
    /// A page of the commit-history log, answering a [`VcsCommand::Log`].
    VcsLog {
        /// How many commits were skipped from `HEAD` (the page offset).
        skip: usize,
        /// The commits in this page, newest first.
        commits: Vec<Commit>,
        /// Whether more commits exist beyond this page.
        has_more: bool,
        /// Every ref per commit hash (branches, remotes, tags, detached
        /// `HEAD`), refreshed with each page.
        labels: std::collections::HashMap<String, Vec<karet_vcs::RefLabel>>,
    },
    /// New commits appeared at the tip (an external `git commit`, amend, or small
    /// rebase detected via file-watching). These should be prepended to the loaded
    /// log without disturbing already-paged history. Emitted spontaneously, never in
    /// answer to a request.
    VcsCommitsPrepended {
        /// The new commits, newest first.
        commits: Vec<Commit>,
    },
    /// A commit's metadata, answering the first stage of [`VcsCommand::CommitDetail`].
    CommitDetailReady {
        /// The commit metadata (message, author/committer, parents, signature). Boxed
        /// to keep this large payload from bloating every other [`Event`] variant.
        detail: Box<CommitDetail>,
    },
    /// A commit's full detail plus its file changes, answering the final stage of
    /// [`VcsCommand::CommitDetail`].
    CommitReady {
        /// The commit metadata (message, author/committer, parents, signature). Boxed
        /// to keep this large payload from bloating every other [`Event`] variant.
        detail: Box<CommitDetail>,
        /// The files this commit changed relative to its first parent, prepared
        /// for the diff view.
        changes: Vec<PreparedChange>,
    },
    /// The diff between two points, answering [`VcsCommand::RangeChanges`].
    RangeReady {
        /// The resolved "before" endpoint, for the compare header (e.g. `origin/main`,
        /// or a short hash).
        base_label: String,
        /// The resolved "after" endpoint, for the compare header (e.g. `HEAD`).
        head_label: String,
        /// Whether the diff was taken from the merge base (three-dot) rather than the tips.
        merge_base: bool,
        /// The files that differ between the two points, prepared for the diff view.
        changes: Vec<PreparedChange>,
    },
    /// A page of a file's history, answering [`VcsCommand::FileHistory`].
    FileHistory {
        /// The file the history is for.
        path: PathBuf,
        /// How many commits were skipped (the page offset).
        skip: usize,
        /// The commits touching the file in this page, newest first.
        commits: Vec<Commit>,
        /// Whether more commits exist beyond this page.
        has_more: bool,
    },
    /// A commit's GitHub verification status, answering
    /// [`VcsCommand::FetchCommitVerification`]. Emitted only on a successful fetch.
    CommitVerification {
        /// The commit this verdict is for.
        hash: String,
        /// The forge's verification verdict.
        status: GithubVerification,
    },
    /// Current GitHub eligibility and authentication state.
    GithubAvailability {
        /// Eligible repository, or `None` when the pinned view must be hidden.
        repository: Option<GithubRepository>,
        /// Authentication state; anonymous when ineligible.
        auth: GithubAuth,
    },
    /// A page of issue search results.
    GithubIssues {
        /// Search result page.
        page: GithubPage<GithubIssue>,
    },
    /// A page of pull requests: search results for
    /// [`GithubCommand::SearchPullRequests`](crate::api::GithubCommand::SearchPullRequests),
    /// or a remote's open pull requests for
    /// [`GithubCommand::ListOpenPullRequests`](crate::api::GithubCommand::ListOpenPullRequests).
    GithubPullRequests {
        /// Result page.
        page: GithubPage<GithubPullRequest>,
    },
    /// Actions workflows and runs loaded together for a layout-stable screen.
    GithubActions {
        /// Repository workflows.
        workflows: GithubPage<GithubWorkflow>,
        /// Recent workflow runs.
        runs: GithubPage<GithubWorkflowRun>,
    },
    /// Repository-aware options for the new-issue form.
    GithubIssueMetadataReady {
        /// Logins which GitHub permits as issue assignees.
        assignees: Vec<String>,
    },
    /// A created issue, also used as the primary issue-detail payload.
    GithubIssueReady {
        /// Issue data.
        issue: GithubIssue,
        /// Complete issue timeline comments.
        comments: GithubPage<GithubComment>,
    },
    /// A pull request detail response, also used after creation.
    GithubPullRequestReady {
        /// Pull-request data.
        pull_request: GithubPullRequest,
        /// Complete issue-conversation comments attached to the pull request.
        comments: GithubPage<GithubComment>,
        /// Commits contained in the pull request, in GitHub's API order.
        commits: Vec<GithubPullRequestCommit>,
        /// Check runs attached to the current head.
        checks: Vec<GithubCheckRun>,
        /// Non-comment conversation activity returned by GitHub's timeline API.
        activity: Vec<GithubPullRequestActivity>,
        /// Timeline-only load failure. The rest of the pull request remains usable.
        activity_error: Option<String>,
    },
    /// A GitHub operation failed without disrupting the session actor.
    GithubError {
        /// The operation that failed.
        operation: GithubOperation,
        /// Safe error message.
        message: String,
    },
    /// Crash-recovery swaps from a previous session were found on startup. The UI
    /// prompts the user to [`DocumentCommand::RecoverSwaps`] or [`DocumentCommand::DiscardSwaps`].
    SwapsFound {
        /// The recoverable swaps.
        swaps: Vec<SwapInfo>,
    },
    /// A visualization graph is ready to render (answers [`WorkspaceCommand::DependencyGraph`]).
    GraphReady {
        /// Which visualization this is.
        kind: GraphKind,
        /// A short title for the view (e.g. the workspace or symbol name).
        title: String,
        /// The neutral graph to render.
        view: karet_core::GraphView,
    },
    /// The loaded settings and provenance for this running session.
    LoadedConfig {
        /// The loaded configuration report.
        report: Box<LoadedConfig>,
    },
    /// The debug session's lifecycle changed (unsolicited).
    DebugState {
        /// The new state.
        state: DebugSessionState,
        /// How the transition should be reported: [`Severity::Error`] for a
        /// session that could not start, [`Severity::Hint`] for a session that
        /// began running or ended normally, and [`Severity::Information`] for the
        /// movements in between — launching, stopping at a breakpoint, resuming.
        ///
        /// The presentation tiers off this rather than off the wording of
        /// `detail`, so rewording a message cannot silently change how loud it is.
        /// [`Severity::Warning`] is unused here on purpose — a consumer is free to
        /// treat it as something that waits to be dismissed.
        severity: Severity,
        /// A short human-readable detail (configuration name, stop reason,
        /// error text), for the status segment and the transition's own report.
        detail: String,
    },
    /// The debuggee stopped; inspection is now valid (unsolicited).
    DebugStopped {
        /// The adapter's reason (`"breakpoint"`, `"step"`, `"exception"`, …).
        reason: String,
        /// The stopped thread the run controls act on.
        thread: i64,
        /// The stop location's file, when the top frame reports one.
        path: Option<std::path::PathBuf>,
        /// The 0-based stop line, when known.
        line: Option<u32>,
    },
    /// The debuggee resumed (unsolicited).
    DebugContinued,
    /// The adapter or debuggee produced output (unsolicited; text may carry
    /// ANSI styling — render through `karet_widgets::ansi`).
    DebugOutput {
        /// The stream it arrived on.
        category: DebugOutputCategory,
        /// The text, possibly multi-line.
        text: String,
    },
    /// The stopped thread's call stack (answers [`DebugCommand::StackTrace`];
    /// empty when the debuggee is not stopped).
    DebugStack {
        /// Top frame first.
        frames: Vec<StackFrame>,
    },
    /// One frame's variable scopes (answers [`DebugCommand::Scopes`]).
    DebugScopes {
        /// The frame the scopes belong to.
        frame: FrameId,
        /// The scopes, adapter order.
        scopes: Vec<DebugScope>,
    },
    /// One reference's children (answers [`DebugCommand::Variables`]).
    DebugVariables {
        /// The handle the variables belong to.
        reference: VariablesRef,
        /// The variables, adapter order.
        variables: Vec<DebugVariable>,
    },
    /// An evaluation result (answers [`DebugCommand::Evaluate`]; a rejected
    /// expression answers with the adapter's error text as the result).
    DebugEvaluated {
        /// The rendered result (or error text).
        result: String,
        /// The handle that fetches the result's children;
        /// [`VariablesRef::NONE`] for a scalar.
        reference: VariablesRef,
    },
    /// The notebook kernel's state (unsolicited: starting, ready, running,
    /// interrupted, or failed).
    NotebookKernelStatus {
        /// The notebook whose kernel this is.
        path: std::path::PathBuf,
        /// How the state should be reported: [`Severity::Error`] for a kernel or
        /// cell that failed, [`Severity::Information`] for progress.
        ///
        /// The presentation tiers off this rather than off the wording of `text`:
        /// a failing cell is worded `stopped at cell 3 (error)`, which no rule
        /// over the prose reliably separates from progress.
        severity: Severity,
        /// A short human-readable status.
        text: String,
    },
    /// One notebook cell finished (unsolicited; the refreshed preview rides
    /// [`Event::DocumentConverted`](Self::DocumentConverted) separately).
    NotebookCellDone {
        /// The notebook.
        path: std::path::PathBuf,
        /// The cell index.
        cell: usize,
        /// Whether the cell raised (an errored cell stops a Run All).
        errored: bool,
    },
    /// The acknowledged breakpoints of one file (answers
    /// [`DebugCommand::SetBreakpoints`]; also unsolicited on late
    /// verification).
    DebugBreakpoints {
        /// The source file.
        path: std::path::PathBuf,
        /// The acknowledged set, in the submitted order.
        breakpoints: Vec<DebugBreakpoint>,
    },

    // --- The remote seam -------------------------------------------------
    /// A document's render-only state advanced.
    ///
    /// The serializable counterpart of the local
    /// [`DocSnapshot`](crate::local::DocSnapshot) stream: same information, but
    /// owned and delta-shaped so it can cross a connection. A local client keeps
    /// using the snapshot channel and never sees this.
    Render {
        /// The document.
        doc: DocumentId,
        /// What changed since the last update for this document.
        update: Box<RenderUpdate>,
    },
    /// How a path should be opened (answers [`Command::ClassifyPath`]).
    PathClassified {
        /// The classified path.
        path: PathBuf,
        /// Its classification, or why it could not be read.
        result: Result<PathClass, String>,
    },
    /// A chunk of a file's bytes (answers [`Command::ReadFileBytes`] and
    /// [`Command::ReadPreviewImage`]).
    FileBytes {
        /// The file read.
        path: PathBuf,
        /// The chunk, or why the read failed.
        result: Result<FileChunk, String>,
    },
    /// The workspace's text files (answers [`Command::ListFiles`]).
    FilesListed {
        /// Paths, in walk order.
        files: Vec<PathBuf>,
        /// Whether the walk stopped at the requested limit, so a client can say
        /// its list is partial instead of implying the workspace is small.
        truncated: bool,
    },
    /// One directory's children (answers [`Command::ReadDirectory`]).
    DirectoryListed {
        /// The directory listed.
        path: PathBuf,
        /// Its children in display order, or why it could not be read.
        result: Result<Vec<DirEntry>, String>,
    },
    /// A filesystem mutation finished (answers [`Command::MutatePath`]).
    PathMutated {
        /// What was attempted — carried back so a client can refresh the right
        /// directories without tracking the request itself.
        mutation: PathMutation,
        /// Success, or why it failed.
        result: Result<(), String>,
    },
    /// The workspace this session is rooted at.
    ///
    /// Emitted on attach. A client cannot assume its own working directory is the
    /// workspace — the files may be on another machine entirely — so the backend
    /// names it, and the shell resolves every relative path against what it is
    /// told rather than where it happens to be running.
    WorkspaceRoots {
        /// The session's roots, first one primary.
        roots: Vec<PathBuf>,
    },
    /// The view state a previous connection checkpointed.
    ///
    /// Emitted once per attach, when the backend answers the client's request to
    /// attach. A connection announces [`WorkspaceRoots`](Self::WorkspaceRoots)
    /// and [`ConfigChanged`](Self::ConfigChanged) before it reads that request,
    /// so both arrive first: a restored tab's path resolves against roots the
    /// client already knows. `None` when this is a fresh session or the stored
    /// blob was dropped.
    ViewStateRestored {
        /// The blob a previous connection stored, verbatim.
        blob: Option<Vec<u8>>,
    },
}
