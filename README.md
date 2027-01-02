# karet

<p align="center">
  <img src="assets/karet.svg" alt="A karet window: the view switcher along the top, the file explorer on the left, a Rust source file with syntax highlighting in the editor, and the status bar along the bottom" width="100%">
</p>

> **Status: beta.** The editor is usable for day-to-day terminal coding.
> Pre-1.0: the `karet-*` library APIs may still change on a minor bump.

`karet` is a terminal IDE: a keyboard-first code editor that behaves less like a
pager and more like a GUI in the terminal — an explorer, panes and tabs, source
control, language servers, a debugger, and a command palette, all in the cells your
terminal already has.

It is built from **`karet-*`**, a Cargo workspace of headless Rust libraries that are
useful on their own. Highlight a snippet, diff two files, read a repository's git
facts, rasterize a PDF page — each is a small crate with a stable API and a minimal
dependency footprint, and none of them drags an editor in with it.

## Install

**[mise](https://mise.jdx.dev)**

```bash
mise use -g github:getkono/karet            # latest release
mise use -g github:getkono/karet@X.Y.Z      # a pinned release
```

or per project, in `mise.toml`:

```toml
[tools]
"github:getkono/karet" = "latest"
```

**Homebrew**

```bash
brew install getkono/tap/karet
```

**Prebuilt binaries** for macOS and Linux (static musl) are attached to every
[release](https://github.com/getkono/karet/releases). There is no Windows build;
build from source there.

**From source** (Rust 1.94+ and a C compiler):

```bash
cargo install --git https://github.com/getkono/karet --locked karet
```

karet wants a modern terminal (kitty keyboard protocol, kitty graphics for images);
`karet --doctor` reports what yours supports. `karet --install-desktop` adds a desktop
launcher.

## Usage

```bash
karet                  # the current directory
karet path/to/repo     # a workspace
karet src/main.rs      # a single file
```

`karet --help` lists every flag. The automation flags (`--capture`, `--seam-query`,
`--command`, …) are unstable.

Bindings follow VS Code. The essentials:

| Key | Action |
| --- | --- |
| `Ctrl+Shift+P` / `F1` | Command palette |
| `Ctrl+P` | Quick open (`@` symbols, `#` workspace symbols, `:` line) |
| `Ctrl+B` | Toggle the sidebar |
| `Ctrl+1`…`Ctrl+8` | Explorer, Search, Source Control, Spelling, Todos, Debug, Problems, Hierarchy |
| `Ctrl+F` / `Ctrl+Shift+F` | Find in file / search the workspace |
| `Ctrl+S` / `Ctrl+K Ctrl+S` | Save / save without formatting |
| `Ctrl+\` | Split right |
| `Ctrl+K S` / `Ctrl+K V` | Seam view / Markdown preview |
| `F5` / `F9` | Start debugging / toggle breakpoint |
| ``Ctrl+` `` | Toggle the terminal |
| `Ctrl+Q` | Quit |

Everything else is in the command palette, with its binding.

## What you get

**Editing.** Multi-caret editing, code folding, sticky scroll, word wrap, and
merge-conflict decorations, across panes, splits, and tabs.

**Navigation.** An explorer with the full file-management set (new, rename, delete,
cut/copy/paste, duplicate, context menu), a symbol outline, quick open, workspace
find-and-replace with regex, case, and whole-word matching (in-file find adds
search in selection, preserve-case replace, and matches to carets), a Todos panel that
collects codetags across the tree, and a Problems panel listing the diagnostics of
every open file, grouped by file and filtered by severity (`s`) or text (`/`); the
status bar's `E`/`W` counts open it.

**Source control.** Status and per-hunk staging, commit and compare views, stash,
the branch lifecycle (create, switch, publish, sync), rebase, cherry-pick, revert,
reset, and blame — both inline and as a detail view. The commit log renders as a
lane-based DAG rather than a flat list; see [`docs/visualizations.md`](docs/visualizations.md).
A commit's changed files are indexed as a foldable directory tree — compacted the
way the Explorer compacts single-child chains, and, in the wide layout, scrolling
independently of the diff beside it (**Commit: Fold All Directories** and its
unfold counterpart are in the palette).

**Language intelligence.** Tree-sitter highlighting with 60+ bundled grammars,
including injected languages, folds, and outlines — the per-extension table is in
[`docs/file-formats.md`](docs/file-formats.md). Language servers are managed from
inside the editor (**Language Servers: Manage**) against an explicit, machine-local
registry, and shared across editor windows by a cross-process broker; the support
matrix is in [`docs/language-servers.md`](docs/language-servers.md). Servers coupled
to a project SDK are marked manual — karet bundles no compiler or toolchain. A DAP
debugger with breakpoints, stepping, and variable inspection is wired end to end
([`docs/debugging.md`](docs/debugging.md)).

**The Seam view** (`Ctrl+K S`). Read a repository by its *seams* rather than its
files: one navigable tree of what is exposed, what can be swapped, what varies before
compile, what crosses the package line, and where that is dangerous. A Cargo
workspace, its nested crates, and Python packages beside them become a single tree
with a root per package. The same query language drives both the filter box and
`--seam-query`, so a narrowing you reach by pressing keys and one a script asks for
are the same string. The index also resolves who calls what, measures each function by
the code it pulls in, and writes that up as a structural report — cycles, hubs, heavy
entry points, dead code, module coupling, each with evidence — to read or hand to a
language model. See [`docs/seam.md`](docs/seam.md).

**Split sessions.** Edit a workspace that lives on another machine without editing
over the network. The session stays with the files; the editor draws where you are:

```bash
karet --client-exec "ssh dev-box karet --serve /srv/repo"
```

Typing, scrolling and repainting are answered locally, so a slow link costs freshness
rather than responsiveness. karet ships no transport of its own — anything that
connects two pipes will do, and `ssh` is better at authentication and encryption than
an editor would be. See [`docs/remote.md`](docs/remote.md).

**Documents and media.** Markdown preview to the side, re-rendering as you type with
the two panes scroll-synced, mermaid diagrams drawn inline, and a curated HTML subset
and local images rendered in place; SVG files previewed as pictures while you edit their
source; TSV files as aligned tables; Jupyter notebooks with
kernel execution; PDF pages; DOCX as read-only markdown; images inline; and a hex
view for everything else. LaTeX has tree-sitter highlighting plus a **LaTeX: Build and
Open PDF Preview** workflow around a local `latexmk`.

**Spellcheck.** Off by default. Install an `en_US` or `en_GB` Hunspell dictionary and
enable it in `setting.jsonc`; the Spelling panel (`Ctrl+4`) then lists every
misspelling across the workspace, and selecting one opens its file at the word.

## Configuration

Settings live in `setting.jsonc` across three layers, with per-language overrides.
[`docs/configuration.md`](docs/configuration.md) is the per-key reference. Every other
document — design goals, the editing spec, file formats, language servers, debugging, the
Seam view, scope, binary size — is listed in the index at [`docs/README.md`](docs/README.md).

Diagnostics are written to daily `karet.log.*` files in the platform state directory;
the seven most recent are kept, `RUST_LOG` tunes verbosity, and `karet --log` prints
the paths.

## The `karet-*` toolkit

One idea runs through the workspace: **accommodate where it counts, and be
opinionated where a sane default serves everyone.**

Flexible on what a consumer actually feels — engines are **headless** (no `ratatui`
unless you opt into a `view` feature), keep a **minimal dependency footprint** so you
can take a small subset, emit **neutral models** any renderer can consume, and depend
only on **pure-Rust** crates with no system libraries. Opinionated where choice is
just surface area — a crate must **earn its existence** through real standalone reuse,
**publishing** is a stricter bar than merely being a separate crate, we **commit to
one best backend** (tree-sitter for syntax), and the quality floor is
**non-negotiable**.

Published to crates.io:

| Crate | Scope |
| --- | --- |
| [`karet-core`](crates/karet-core) | Shared vocabulary: text coordinates, neutral models, neutral edits |
| [`karet-text`](crates/karet-text) | Rope buffer, undo/redo, EOL/encoding detection, atomic save |
| [`karet-treesitter`](crates/karet-treesitter) | Shared parse host: parser pool, incremental trees, language injection |
| [`karet-syntax`](crates/karet-syntax) | Highlighting, folds, semantic blocks, symbol outlines |
| [`karet-theme`](crates/karet-theme) | Token palette, VS Code JSON theme loader, contrast checking |
| [`karet-diff`](crates/karet-diff) | Histogram line diff, side-by-side alignment, per-hunk staging |
| [`karet-filetype`](crates/karet-filetype) | Path → file type and renderer routing; dependency-free |
| [`karet-pdf`](crates/karet-pdf) | Pure-Rust PDF page rasterization |
| [`karet-jsonrpc`](crates/karet-jsonrpc) | Protocol-agnostic JSON-RPC 2.0 client core |
| [`karet-lsp`](crates/karet-lsp) | Async LSP client emitting neutral models |
| [`karet-vcs`](crates/karet-vcs) | Git facts: `gix` reads, hardened `git`-CLI writes |
| [`karet-search`](crates/karet-search) | In-file and workspace search/replace, gitignore-aware walk |
| [`karet-editor`](crates/karet-editor) | The editor widget: gutter, folds, sticky scroll, multi-caret; a read-only TSV table |
| [`karet-fileview`](crates/karet-fileview) | Read-only file views: hex, terminal image, SVG rasterizer, placeholder |

The other `karet-*` crates are `publish = false`.

[`blameline`](crates/blameline) is the deliberate exception: a standalone semantic
git-blame library on its own SemVer line, not `karet`-branded and with no `karet`
coupling in its public API. See [its README](crates/blameline/README.md).

## Development

Requires [rustup](https://rustup.rs) (stable, plus nightly `rustfmt`), a C compiler,
and [mise](https://mise.jdx.dev).

```bash
mise install        # tools, including hk
hk install          # git hooks
cargo run -- .
```

`mise tasks` lists the tasks. `mise run verify` is the merge gate: the
pre-push hook runs it, and CI runs the same gates through
[vibe-check](https://github.com/getkono/vibe-check). Conventions are in
[`AGENTS.md`](AGENTS.md).

## Versioning and releases

All `karet-*` crates share one workspace version and release in **lockstep**;
`blameline` runs its own SemVer line on an independent cadence.

Version bumps, CHANGELOGs, git tags, GitHub Releases, and crates.io publishing are
automated by [release-plz](https://release-plz.dev). Publishing uses crates.io
[Trusted Publishing](https://crates.io/docs/trusted-publishing) (OIDC) — no long-lived
tokens. A release also cross-compiles the `karet` binary for four targets, attaches
them to a `v{version}` release, and refreshes the Homebrew tap.

## Contribution policy

Issues will receive a response within one week. Karet tools and libraries will remain
open-source and publicly available.

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE).
