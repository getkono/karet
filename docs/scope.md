# Scope — deliberate non-goals

What karet has decided **not** to build, so the decision is written down once
instead of being relitigated per issue. Each row is a standing decision: the
feature is out of scope until this document says otherwise. (Pattern borrowed
from `dependable`'s `docs/SCOPE.md`.)

For what karet *is* trying to be, see the [design goals](goals.md); for what it
does today, the [README](../README.md) feature tour and the
[docs index](README.md).

## In scope

Recorded here because each was weighed against the non-goals below and kept:

- **Integrated terminal** — a terminal pane inside karet
  ([#387](https://github.com/getkono/karet/issues/387)).
- **AI inline completion** — ghost-text suggestions from a language server's
  LSP `textDocument/inlineCompletion`, rendered as virtual text
  ([#393](https://github.com/getkono/karet/issues/393)). karet talks to the
  server, never to a model or an agent directly.
- **Modal editing** — an opt-in vim/helix-style layer over the default
  VS Code keymap ([#389](https://github.com/getkono/karet/issues/389)).
- **Task runner** — running a project's build and test tasks from the editor
  ([#390](https://github.com/getkono/karet/issues/390)).

[Agent sessions (ACP)](#agent-sessions-acp) remain out of scope.

## TUI theming

**Out of scope.** karet ships one built-in dark theme and loads
[VS Code JSON themes](configuration.md#workbench) via `workbench.colorTheme` —
that is the whole theming surface. **Settings: Select Color Theme…** is a way
to choose among those themes, not a new surface: it lists the built-in theme
and the `.json` themes in the [`themes` directories](configuration.md#color-themes),
previews the highlighted one live, and keeps the pick for the session only.

Deliberately not built:

- **TextMate `.tmTheme` loading.** VS Code JSON is the one blessed interchange
  format; a second loader would double the palette-mapping surface for a format
  the target audience has largely migrated off. (Earlier docs claimed `.tmTheme`
  support; no such loader ever shipped, and the claim is now retired.)
- **A karet-native theme format.** Author themes for VS Code, load them here.
- **Chrome/UI theming beyond the palette** — configurable borders, chrome
  layouts, per-panel styling. The `TokenId`/`ThemeRole` vocabulary in
  `karet-core` is the complete customization surface, and
  widgets resolve every color through it.
- **A light built-in theme.** Load a light VS Code theme instead; the contrast
  checker in `karet-theme` keeps it legible.

## Terminal graphics

Kitty graphics protocol plus a truecolor half-block fallback, detected at
runtime — **sixel and iTerm2 protocols are out of scope**
(`karet-fileview/src/image.rs` states this at the module level), as is
`ratatui-image` (its build script needs the system C library `chafa`, which the
[no-system-deps rule](../AGENTS.md#design-principles) forbids).

## Markdown preview

**No HTML layout engine.** The preview renders CommonMark with GitHub tables, task
lists and strikethrough, and maps a curated subset of embedded HTML onto the same
render model — text formatting, links, images, headings, lists, `<details>`, and
horizontal alignment. [file-formats.md](file-formats.md#markdown-preview) catalogues
exactly what renders how. Rendering HTML "positionally correct"
([#295](https://github.com/getkono/karet/issues/295)) was weighed and declined: no
pure-Rust engine lays HTML out onto a terminal grid, and embedding a browser-grade one
would outweigh the editor and break the
[minimal-dependency and one-backend rules](../AGENTS.md#design-principles).

Deliberately not built:

- **Positional layout beyond alignment.** `align="center"`/`"right"` and `<center>`
  are honoured; floats, `style=`/CSS, tables used for layout, and side-by-side
  columns are not. Images in one paragraph stack vertically, and an HTML `<table>`
  reads as plain text, a line per row. Tags outside the subset keep their text and lose their
  markup.
- **Remote images.** The preview never makes a network request: an `http(s)` image —
  a CI badge — renders as a chip naming its alt text that links to it. Opening a file performs no
  network I/O, and a README must not be able to phone home through an image.
- **Active content.** `<script>`, `<style>`, `<iframe>` and `<object>` vanish with
  their content; forms and embedded media are not interactive.
- **Downscaled preview images.** An image is shown at its native resolution, one
  image pixel per screen pixel on the terminal's real cell size, and shrinks only to
  fit the pane's width. On a [Kitty](#terminal-graphics) terminal it is transmitted
  once, in full, and drawn through unicode placeholders — ordinary cells, so it
  scrolls, clips to its pane and sits under popups like text, and nothing is re-sent
  as it moves. WezTerm and Konsole speak Kitty graphics but not its placeholders, tmux
  drops the transmissions unless its passthrough is configured, and every other
  terminal has neither, so there the image falls back to truecolor half-blocks: two
  pixels a cell, area-averaged, the most a text grid can show.
- **Images the preview will not load** render as chips: SVG, GIF, BMP, ICO, animated
  WebP and any other format Gamut does not decode; absolute paths and anything resolving outside
  the workspace (`../`, symlinks); files over the 10 MiB guard or images over
  4096×4096 pixels.
- **Watching image files.** A changed image is picked up on the preview's next
  re-render (an edit, a resize) at least a second after it was last checked, not by
  watching the file.

Accepted rough edges, not bugs:

- An image takes as many preview lines as its height needs but a single source line,
  so the two panes' scroll sync jumps across it.
- An image taller than 297 lines — Kitty's placeholders address no more rows — is
  shrunk to that height; only an image thousands of pixels tall at a small font
  reaches it.
- A TIFF — or a JPEG or extended WebP whose size lies past its first 64 KiB —
  reserves its rows only once decoded, so the layout shifts once; such an image
  decodes as soon as the document is laid out, not when it is scrolled into view.
- A screen whose images together decode to more than the 256 MiB budget keeps them
  all while they are on screen rather than re-decoding them.
- Chips are clickable in the preview only; hover popups, dialogs and the GitHub
  surfaces render images as chip text, led by a fixed `🖼` rather than the icon
  style's glyph. A lean build (`--no-default-features`)
  renders every image as a chip.

This reopens on **proven demand** for a specific construct, which is then added to
the subset — not on the arrival of an HTML engine.

Not affected: the image tab, PDF pages, and the notebook and DOCX previews (whose
converters already reduce embedded images to placeholders).

## SVG preview

The [preview](file-formats.md#svg-preview) draws a static picture of the document being
edited. Deliberately not built:

- **External references.** A file or URL the document names is never read or fetched, for
  the reason the Markdown preview fetches no [remote image](#markdown-preview): opening a
  file must not phone home, nor read other files on a document's say-so.
- **Scripts, animation and interaction.** The picture is one still frame.
- **SVG images inside a Markdown preview** stay chips, as listed above.
- **Zoom and pan.** The picture fits its pane.

## Syntax backends

Tree-sitter only. No syntect, no TextMate grammars, no dual-backend
abstraction — see "commit to one best backend" in
[AGENTS.md](../AGENTS.md#design-principles).

## Agent sessions (ACP)

**Out of scope.** karet does not run coding agents: no ACP client crate, no
session daemon, no Agents/Agent views. The
[Agent Client Protocol](https://agentclientprotocol.com/) epic
([#193](https://github.com/getkono/karet/issues/193) and its sub-issues) was
designed in full and closed unbuilt — a daemon, a harness registry, a
bidirectional request seam, and a PTY karet does not have add more surface than
the editor core itself, for demand nobody has demonstrated. Run the agent in a
terminal beside karet. In-karet Git worktree management went out with the epic;
it existed only as the agent substrate, and would have to earn its way back on
its own merits.

This reopens on **proven demand**, not on protocol news. The closed issues keep
the full design if that day comes.

Not affected: the prerequisites that already landed and stand on their own —
`karet-jsonrpc` (including its `LineDelimited` framing), the transcript /
`TextArea` / dialog / spinner widgets, and the `View` layer above tabs.
