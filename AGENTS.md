# karet

A **Cargo workspace** (edition 2024): a toolkit of reusable primitives for
building TUI code editors, plus the `karet` application that composes them.

## Goal: independent, reusable libraries

Every crate except the `karet` app is a **standalone library with a stable public
API** and a **minimal dependency footprint**, so a consumer can depend on a small
subset (e.g. "highlight a snippet", "diff two files", "render markdown") without
pulling in unrelated heavy deps. Only the **app** is exempt from these rules. The
principles below say how we hold that line.

## Design principles

One framing runs through every decision: **accommodate where it counts, and be
opinionated where a sane default serves everyone**. We stay flexible on the axes a
downstream consumer actually feels — what they depend on, what they render with —
and we refuse to relitigate the axes where choice only adds surface area.

**Accommodate where it counts** — the reuse promise; keep the consumer free:

- **Minimal dependency footprint** — a consumer depends on a *small subset*.
  Internal deps stay lean so a narrow use case ("diff two strings", "highlight a
  snippet") never drags in heavy unrelated crates. Mind the publish closure:
  `cargo publish` forces every dep — including optional `view`-feature deps — to be
  published too, so the published set must be dependency-closed.
- **Headless by default** — engines carry no `ratatui`; presentation is the
  consumer's choice. Any TUI widget an engine offers lives behind an off-by-default
  **`view`** feature, so headless consumers get zero ratatui.
- **Neutral models, decoupled by inversion** — producers (`karet-lsp`, `karet-vcs`)
  emit neutral `karet-core` models (`Decoration`, `Diagnostic`,
  `Symbol`); renderers (`karet-editor`, `karet-widgets`) consume them. Only the app
  wires a producer to a widget — no widget crate depends on a producer crate.
- **Serde-ready `Backend` seam** — the headless `karet-session` backend owns the
  documents/workspace and runs the producers behind a `Command`/`Event` vocabulary
  and a `Backend` trait. Presentation talks to it only through that seam, which is
  why the client-server split landed as an *additive* change rather than a rewrite:
  the same trait drives an in-process session and one on another machine, and no
  rendering code can tell which. karet ships **no transport** — `karet-session`'s
  `remote` module speaks a framed protocol over any `AsyncRead`/`AsyncWrite`, and
  supplying the stream is `ssh`'s or a multiplexer's job. See
  [`docs/remote.md`](docs/remote.md).
- **No system dependencies** — nothing needs `pkg-config` or links a third-party
  system C library (OS-syscall shims like `inotify-sys`/`windows-sys` are fine;
  `openssl-sys`-style bindings are not); verify with `cargo tree`. The one scoped
  exception to "pure Rust" is deliberate: tree-sitter (our sole syntax backend)
  and its grammar crates compile vendored C via `cc`, so a C compiler (and, for
  cross-builds, a cross C toolchain) is required whenever any `lang-*` feature is
  on. Everything else (PDF, DOCX, images, TLS) is pure Rust by policy.

**Opinionated where sane defaults** — one blessed way; shrink the decision surface:

- **A crate must earn its existence** through genuine standalone reuse *and* a
  distinct separation of concerns. A piece with no independent reuse story is a
  **module inside a larger crate**, not its own crate — e.g. terminal-image
  rendering, the keymap engine, the clipboard. Over-fragmentation is just boilerplate.
- **Publishing is a stricter bar than crate-existence** — internal-but-separate is
  fine; crates.io requires a real *external-consumer* story. Gate `publish`
  conservatively: unset on the publishable few, `publish = false` on the rest.
- **Commit to one best backend** rather than a multiple-backend abstraction — e.g.
  tree-sitter only for syntax, not a syntect+tree-sitter dual path. The documented
  exception: `karet-vcs` reads via `gix` in-process but performs writes/network
  through hardened `git` subprocesses, so user hooks, signing, and credential
  helpers keep working (requires `git` on `PATH`).
- **Lockstep versioning** for the `karet-*` crates (one workspace version); a truly
  standalone library (`blameline`) may run its own SemVer line — the deliberate
  exception, not the rule.
- **Quality is non-negotiable** — nightly rustfmt, `missing_docs`, and clippy
  denying `unwrap`/`expect`/`panic`/`todo`/`unimplemented` in library code (the app
  opts out of the docs lint; a deliberate stub needs a justified `#[allow]`). This
  floor is workspace policy, not a per-crate choice. See [Quality](#quality).

## Versioning

All `karet-*` crates share one version (`version.workspace = true`) and release in
**lockstep**. Internal deps use `{ path, version }` so each library is
independently publishable yet version-synced. Common metadata (license, repo,
edition, …) and all dependency versions are centralized in `[workspace.package]`
and `[workspace.dependencies]`.

The lone exception is **`blameline`**, a standalone library on its own SemVer line
published on an independent cadence — it is not `karet`-branded and
carries no `karet` coupling in its public API, so lockstep would only get in its way.

## Crates

Engines are headless; `view` = ratatui widget behind the `view` feature; **pub** =
published to crates.io (everything else is `publish = false`).

| crate | role | pub | one-line scope |
|---|---|---|---|
| `karet-core` | foundation | ✓ | shared vocabulary: text coords, neutral models (Diagnostic/Decoration/Symbol/Completion/Hover/`DirEntry`/…), neutral edits, `GraphView`, `SymbolProvider`, `TokenId` |
| `karet-filetype` | engine | ✓ | single registry: path → file type (name, category, per-`IconStyle` icon) + renderer routing (`FileKind`/`classify`); dependency-free |
| `karet-text` | engine | ✓ | rope buffer, undo/redo, dirty/save, EOL/encoding detection, atomic save |
| `karet-treesitter` | engine | ✓ | shared tree-sitter parse host (parser pool, incremental trees, queries, **language injection** → layered trees) |
| `karet-syntax` | engine | ✓ | tree-sitter highlighting (incl. **injected** languages), fold regions, semantic blocks, symbol outlines, inline macros; `lang-*` pass-through + `all-languages` forward grammar choice to the parse host |
| `karet-theme` | engine | ✓ | token palette, VS Code JSON theme loader (`vscode` feat), ratatui styles + contrast (`view` feat) |
| `karet-diff` | engine | ✓ | pure text diffing: histogram line diff, side-by-side alignment, intra-line highlights, unified-diff parse, per-hunk staging, prepared-diff model (`PreparedDiff`); ratatui painters behind `view` |
| `karet-graph` | engine | — | DAG lane-assignment layout; `view` paints the commit-rail gutter and flattens `karet_core::GraphView` into styled tree rows (plain-style slots, no theme dep) |
| `karet-markdown` | engine | — | markdown (plus a curated embedded-HTML subset, no layout engine) parse → wrap → render model, with source-line anchors for scroll sync and image rows reserved through a consumer's `ImageSizer`; `highlight` colours code fences (`lang-common`/`all-languages` bundle the grammars), `view` paints ratatui (incl. a scrollable `MarkdownView`) |
| `karet-cbor` | engine | — | CBOR decode/encode ↔ editable diagnostic-notation text (via `ciborium`); no presentation |
| `karet-docx` | engine | — | DOCX (OOXML) parse → neutral document model → markdown text, hand-rolled on deflate-only `zip` + `quick-xml` (pure-Rust, no zstd/bzip2); no presentation |
| `karet-notebook` | engine | — | Jupyter `.ipynb` (nbformat 4) parse → round-trip-preserving model → markdown text; `kernel` feat adds kernelspec discovery + a kernel client over pure-Rust ZMTP (`zeromq`/`jupyter-protocol`/`hmac`); no presentation |
| `karet-pdf` | engine | ✓ | pure-Rust PDF page → RGBA rasterization (via `hayro`); no presentation |
| `karet-jsonrpc` | engine | ✓ | protocol-agnostic JSON-RPC 2.0 client core: outgoing envelopes, `classify`, the correlation actor (id allocation, pending map, timeouts, bounded outbound queue, close protocol, fail-all-on-EOF), framing behind a `Framing` trait (`ContentLength`, `LineDelimited`); no karet deps |
| `karet-lsp` | engine | ✓ | async LSP client → core models over `karet-jsonrpc` (headless; ratatui popups live in `karet-widgets`) |
| `karet-dap` | engine | — | async DAP client: stdio/spawn-then-TCP transports over `karet-jsonrpc`'s Content-Length framing (`framing::content_length`), capability-gated handshake, run controls, threads→stack→scopes→variables, evaluate; `publish = false`, consumed by `karet-session`'s debugger orchestration |
| `karet-vcs` | engine | ✓ | git facts engine: status/branches/log/commit detail/stash/staging/remotes — `gix` reads + hardened `git`-CLI writes; headless |
| `karet-github` | engine | — | headless GitHub REST client (issues, PRs, checks, workflows); generated from a vendored OpenAPI spec at build time; consumed only by `karet-session` |
| `karet-search` | engine | ✓ | in-file + workspace search/replace, plus the shared gitignore-aware file walk (`walk_text_files`); only karet dep is `karet-filetype` (shared binary sniff) |
| `karet-seam` | engine | — | a repository's **seams** as a queryable index: package discovery (Cargo, Python, Node, Swift, Gradle, Maven, CMake/Meson/Make) → containment tree with a root per package, regrouped so members sit under the type they belong to whatever syntax declared them, per-lens facets (api/substitution/variation/boundary/hazard), edges, `cfg` configurations, and a predicate query language; a **call tier** (one tree-sitter call query per language → name-resolved `calls` edges tagged with how sure they are → per-function own/inclusive/tree-weighted lines as lower and upper bounds, `reach:`/`callers:` terms, and a structural report — hotspots with call-tree evidence, module coupling, a precision ledger — as Markdown or JSON); builds in parallel (rayon) and emits a replayable per-file `FileContribution` so a caller can cache it; `lang-rust`/`lang-python`/`lang-typescript`/`lang-swift`/`lang-kotlin` mappings, plus `lang-c`/`lang-cpp`/`lang-java` (containment and `api` only; the other lenses are declared unread) |
| `karet-watch` | engine | — | debounced cross-platform FS-watch → neutral `FsEvent` Tokio stream; enumerates off-thread (headless) |
| `karet-fuzzy` | engine | — | fuzzy match + ranking (nucleo-backed, smart case), shared by widgets and completion |
| `karet-session` | backend | — | headless editor backend: owns documents/workspace, orchestrates producers, applies `Command`s, emits `Event`s; runs layered highlighting on a background worker; holds format-on-save, spell-check (per-document *and* a workspace-wide scan worker), settings/session, workspace path I/O; also runs DAP debugging, GitHub forge calls, the seam index, workspace search, the TODO scan, the managed-LSP registry, notebook kernels, AI commit messages, `Cargo.toml` dependency hints, the built-in TOML language server and formatter, and the `Cargo.lock` dependency graph (module map in its crate doc); `remote` serves the same seam over any byte stream |
| `karet-supervisor` | infra | — | hidden alternate entry points of the `karet` binary: a process-group supervisor that outlives-and-kills external process trees with the editor, and the cross-process LSP broker (one per server+root, shared by editor windows over an authenticated loopback socket); the app dispatches to the entry points, and `karet-session` uses it to own the language servers, debug adapters, notebook kernels and LaTeX builds it spawns |
| `karet-widgets` | widget | — | ratatui UI toolkit: file tree (renders supplied listings; reads no directories), completion popup, toasts, pane layout + drop zones, multi-select model, UI glyphs; LSP hover popup behind the `hover` feat |
| `karet-editor` | widget | ✓ | the editor widget: gutter, folds, sticky scroll, word wrap, multi-caret, merge-conflict decorations; `read_only` mode |
| `karet-fileview` | widget | ✓ | read-only file-view primitives: hex view + terminal image (behind `raster`/`images`) + SVG rasterizer (`svg`, via `resvg`; never reads or fetches what a document references) + placeholder, plus `FileKind`/`classify` re-exports; composition is the consumer's |
| `karet` | app | — | composition root / TUI client, local or split across two machines (`--serve` / `--client`); merges the clipboard + input (keymap) modules; default-on media/document/terminal features (see `crates/karet/Cargo.toml`) gate the optional deps (`--no-default-features` → lean build, see `docs/binary-size.md`); `publish = false` |
| `blameline` | standalone | ✓ | semantic git-blame (via `gix`): grouped whole-file blame by default (pure Rust, no C compiler); tree-sitter function narrowing opt-in behind `treesitter` + `lang-*` (`all-narrowing-languages`); serde/JSON output; on its **own** SemVer line (see [Versioning](#versioning)) |
| `xtask` | dev tool | — | repo verification tasks run by `mise`/CI (`file-lines` code-line ceiling, `publish-closure`, `publish-ready`) plus the `readme-svg` generator; version `0.0.0`, never shipped |

## Quality

The merge gate is one composite task, which the pre-push hook runs:

```bash
mise run verify
```

CI (`.github/workflows/vibe-check.yml`) runs the same gates through
[vibe-check](https://github.com/getkono/vibe-check), configured in
`vibe-check.toml`: `format-check`, `lint`, `test` and `coverage` as vibe-check
builtins, the rest as commands that call the mise tasks. The two lists are
separate, so a gate added to `verify` needs an entry in `vibe-check.toml` too.

`verify` = `file-lines` (800 code-line ceiling per `.rs`, via `xtask` + tokei) →
`publish-closure` (publishable crates only depend on versioned, publishable
workspace crates) → `publish-ready` (builds `.crate` archives against release-time
dep sources) → `format-check` (**nightly** rustfmt, `cargo +nightly fmt` —
plain `cargo fmt` uses the wrong toolchain) → `lint` (`cargo clippy --workspace
--all-targets --all-features -- -D warnings`) → `test` (`cargo test --workspace
--all-features`) → `build-lean` (app/fileview builds across feature subsets, plus
`cargo test -p karet --no-default-features` so the lean app's tests run) →
`coverage` (`cargo llvm-cov`, no threshold; CI uploads the report as the
`coverage-report` artifact). `test` also runs the
real-process language-server suite: that suite is gated on `required-features
= ["testbed"]`, and `--all-features` turns `testbed` on, so no extra command is
needed. The individual tasks
(`mise run test`, `mise run lint`, `mise run format-check`, …) exist for quick
iteration; CI additionally checks Conventional Commits (`convco`) on pull
requests, checks the `rust-version` floors (`mise run msrv` for the published
crates, vibe-check's `rust.msrv` builtin for every crate) and runs
`mise run feature-subsets`, which `cargo test`s the grammar,
theme and blameline feature subsets `--all-features` never builds, `cargo
check`s the headless engines without `view`, and runs `cargo clippy` on
`karet-session`'s default and `--no-default-features` builds. It stays out of `verify`, so the
pre-push hook does not run it.

Format Rust with `mise run format`, never with an editor's format-on-save:
rust-analyzer runs whatever `rustfmt` is on `PATH` (through rustup, the stable
toolchain in `rust-toolchain.toml`), which ignores the unstable options in
`rustfmt.toml`, so its output can fail `format-check`. The
tracked project layer `.karet/setting.jsonc` therefore sets
`editor."[rust]".formatOnSave` to `false`, so saving a `.rs` file in karet here
leaves its formatting alone; other editors need the equivalent setting.

One task is deliberately **not** in `verify`: `mise run test-servers-live`
really installs and starts every managed language server from upstream. It
needs network and takes minutes, so it is opt-in — see the testing policy.

## Conventions

- Every `pub` item needs a doc comment (`missing_docs` lint); add `#[must_use]` on
  value-returning fns where ignoring the result is a likely bug.
- No `unwrap`/`expect`/`panic!` in library code — surface errors via
  `thiserror`-derived types (clippy-enforced, tests included). The `karet` app opts
  out. In tests, use `?`, `unwrap_or_default()`, or `assert!` instead.
- Keep `clippy` clean at `-D warnings`; `#[allow(...)]` needs a justifying comment.
- ratatui rendering goes behind the `view` feature; never make a headless engine
  depend on `ratatui` unconditionally.
- Content engines expose their entry point as `parse(input) -> Result<Model, Error>`
  (`karet_diff::parse`, `karet_docx::parse`, …) — the one blessed verb for
  "bytes/text in, neutral model out". New engines follow it; published types keep
  their names (no breaking renames just to satisfy the convention). Grandfathered
  exceptions, documented rather than churned: `karet_markdown::parse` is
  infallible by design (markdown has no invalid input), `karet-cbor` exposes the
  editor seam `decode_to_text`/`encode_from_text`, `karet-pdf`/`karet-theme`
  keep their published `Document::load`/`Theme::load_vscode` constructors, and
  `karet-seam` takes a *filesystem location* rather than content
  (`index_package`/`index_workspace`) — it already spends the `parse` verb correctly on
  `query::parse`, which is the text-in/model-out entry point it does have.

## UI loading states

- User actions that activate a view should update the visible surface immediately,
  then lazy-load expensive details behind it. For example, clicking a commit in the
  Source Control graph opens a pending commit view immediately; the commit metadata
  and changed-file diffs fill in when the backend answers.
- Avoid flashing loading text for fast paths. Use the shared app threshold
  (`LOADING_REVEAL_DELAY`, currently 200ms) and render a stable, muted placeholder
  only after work remains pending beyond that delay. Schedule a repaint at the
  threshold so the placeholder appears even if no input arrives.
  - The one recorded exception is the tab **save spinner** (`SPINNER_DELAY` in
    `crates/karet/src/ui.rs`), which reveals at 1s. It is deliberately slower:
    nearly every save finishes imperceptibly, and the tab's one-cell status slot
    already shows the unsaved `●` until the save lands, so a 200ms spinner would
    flicker on ordinary saves without telling the user anything new. A save can
    still take seconds (format-on-save waits on the language server), and past
    1s the spinner appears. Keep it at 1s rather than `LOADING_REVEAL_DELAY`.
- Keep delayed loading states layout-stable: reserve the destination pane/tab
  immediately, clear stale detail while a new detail request is pending, and ignore
  stale async responses that no longer match the selected item or open view.

## Testing policy

Pragmatic and keyed to what a crate *is* — we spend test effort where it buys
correctness and stay light where it would only tax velocity.

- **Baseline (every crate):** tests live in-file under `#[cfg(test)] mod tests`;
  **test every new public item**. Reach for a `tests/` integration dir only to
  exercise a public API across the crate boundary (as `blameline`, `karet-cbor`,
  and `karet-docx` do). `tempfile` is the sanctioned scratch-tree dev-dep — no snapshot/property
  framework is mandated; adding `insta`/`proptest` is a case-by-case call.
- **Headless engines** (`karet-core`, `karet-text`, `karet-diff`, `karet-syntax`,
  `karet-vcs`, …): the primary test investment. Logic is pure and cheap to cover —
  aim for complete unit coverage of the model and its edge cases strictly using high-value test cases and for regression using justified adversarial tests.
- **`view`-feature engines:** test the **headless model exhaustively**; the optional
  renderer gets light `Line`/`Buffer`-level tests **at most**, run under
  `--features view` (see `karet-graph`). A thin, lightly-tested renderer is an
  **accepted tradeoff** — don't block on it.
- **Widget crates** (`karet-editor`, `karet-widgets`, `karet-fileview`): rendering
  *is* the product — render-test by rendering into a ratatui `Buffer` and asserting
  on cells (fg/bg/`Modifier`); test any extractable headless logic directly.
- **Backend (`karet-session`):** cover the `Command`/`Event` contract — commands in,
  events/state out — since that seam is the API everything downstream depends on.
- **App (`karet`):** module-level unit tests (already dense) are the norm; a
  black-box binary smoke test is a **known gap** — welcome, not required.
- **Process doubles:** where the thing under test *is* a process boundary — the
  language-server supervisor and broker — an in-memory double proves nothing, so
  `karet-session` builds `karet-testbed` behind its off-by-default `testbed`
  feature and spawns it. Those tests live in `crates/karet-session/tests/`
  because `CARGO_BIN_EXE_*` is set only for integration targets.
- **Live-service tests** are `#[ignore]`d and never run by `mise run verify`, so
  the merge gate provably makes no network request. They exist only where an
  offline double cannot observe upstream drift — today just the managed
  language-server catalogue, where a renamed release asset or a withdrawn
  publisher digest is invisible to any fixture. Run them deliberately with
  `mise run test-servers-live`, and keep them reporting a table of every case
  rather than aborting on the first failure.
- **Coverage** (`mise run coverage`) is a **signal, not a gate** — no numeric
  threshold blocks a merge. Judgment over a percentage.
