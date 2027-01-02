# Supported file formats

This is the catalogue of file formats karet recognizes. It is backed by a single
crate, [`karet-filetype`](../crates/karet-filetype), which every other crate
consumes:

- **Identity & icons** — `karet-filetype` resolves any path to a `FileType`
  with independent display, grammar, LSP, and configuration identities plus a
  `Category` and icon per `IconStyle`. The explorer and activity bar render the
  presentation metadata; parsers and servers consume only their own identity.
- **Renderer routing** — `karet-filetype::classify` returns a `FileKind` that
  decides which widget opens a file (editor / image / hex / placeholder).
- **Syntax highlighting** — tree-sitter grammars live in
  [`karet-treesitter`](../crates/karet-treesitter), gated behind `lang-*`
  features; `karet-filetype` supplies display names for languages without a
  bundled grammar.

To add or change a format, edit the `REGISTRY` table in
`crates/karet-filetype/src/registry/table.rs` (one row per type, carrying its
comment tokens and auto-closing pairs) and, if it should be
highlighted, add a grammar in `crates/karet-treesitter`.

## Icon styles

Chosen with `--icons <nerd|unicode|ascii>` (or the `KARET_ICONS` env var);
the default is **Nerd Font**.

| Style | Files | Directories | Notes |
|---|---|---|---|
| `nerd` (default) | per-file-type glyph | chevron + folder glyph | needs a [Nerd Font](https://www.nerdfonts.com/) |
| `unicode` | per-category geometric glyph | chevron only | 1-cell BMP symbols, widely supported |
| `ascii` | blank | `>` / `v` chevron | maximally portable |

## Syntax highlighting (bundled tree-sitter grammars)

These extensions highlight via a compiled-in grammar (the `karet` app enables the
`all-languages` feature). This table mirrors the registry in
`karet-filetype/src/registry/table.rs` and the grammar catalog in
`karet-treesitter/src/registry.rs`; changes there must update it in the same
change.

**Programming languages**

| Language | Extensions |
|---|---|
| Rust | `rs` |
| Python | `py`, `pyi`, `pyw` |
| JavaScript / JSX | `js`, `mjs`, `cjs`, `jsx` |
| TypeScript / TSX | `ts`, `mts`, `cts`, `tsx` |
| Go | `go` |
| C | `c`, `h` |
| C++ | `cc`, `cpp`, `cxx`, `hpp`, `hh`, `hxx` |
| C# | `cs` |
| Java | `java` |
| Kotlin | `kt`, `kts` |
| Swift | `swift` |
| Scala | `scala`, `sbt`, `sc` |
| Ruby | `rb` |
| PHP | `php` |
| Lua | `lua` |
| Haskell | `hs`, `lhs` |
| OCaml | `ml`, `mli` (interface grammar) |
| Elixir | `ex`, `exs` |
| Erlang | `erl`, `hrl` |
| Dart | `dart` |
| R | `r` |
| Zig | `zig` |
| Perl | `pl`, `pm` |
| Clojure / EDN | `clj`, `cljs`, `cljc`, `edn` |
| Emacs Lisp | `el` |
| Vim script | `vim` |

**Web and markup**

| Language | Extensions |
|---|---|
| HTML / XHTML | `html`, `htm`, `xhtml` |
| CSS | `css` |
| SCSS / Sass | `scss`, `sass` |
| Less | `less` |
| Vue | `vue` |
| Svelte | `svelte` |
| Astro | `astro` |
| ERB | `erb` |
| XML / SVG | `xml`, `svg` |
| Markdown | `md`, `markdown`, `mdown`, `mkd`, `README` — layered block + inline grammar, including fenced-language injection |
| MDX | `mdx` |
| reStructuredText | `rst` |
| AsciiDoc | `adoc`, `asciidoc` |
| TeX / LaTeX | `tex`, `sty`, `cls` |

**Data, config, and build**

| Language | Extensions / filenames |
|---|---|
| JSON / JSONC / JSON5 | `json`, `jsonc`, `json5` |
| YAML | `yml`, `yaml` |
| TOML | `toml` |
| INI | `ini`, `cfg`, `conf` |
| Pkl | `pkl` (formatted by the installed `pkl`, see [configuration](configuration.md#pkl)) |
| Properties / dotenv | `properties`, `.env` |
| SQL | `sql` |
| GraphQL | `graphql`, `gql` |
| Protobuf | `proto` |
| CBOR diagnostic | `cbor` (via the CBOR text seam) |
| Dockerfile | `Dockerfile`, `Containerfile` |
| Makefile | `mk`, `Makefile`, `GNUmakefile`, `makefile` |
| CMake | `cmake`, `CMakeLists.txt` |
| Git config | `.gitmodules` (INI grammar) |
| EditorConfig | `.editorconfig` (INI grammar) |
| Lockfiles | `Cargo.lock`, `poetry.lock` (TOML) · `package-lock.json`, `composer.lock`, `Pipfile.lock` (JSON) · `pnpm-lock.yaml` (YAML) · `yarn.lock` (dedicated grammar) |

**Shells**

| Language | Extensions |
|---|---|
| Shell | `sh`, `bash` |
| Zsh | `zsh` |
| Fish | `fish` |
| PowerShell | `ps1`, `psm1` |
| Batch | `bat`, `cmd` |

## Recognized for icons / labels (no bundled grammar)

These get an icon, a display name, and renderer routing, but open as plain
(un-highlighted) text. Highlighting can be added later by wiring a grammar.

- **Data:** CSV, TSV (with a [table preview](#tsv-preview)), generic `*.lock` files not matched by a known lockfile name.
- **Config:** git dotfiles (`.gitignore`, `.gitattributes`, `.gitkeep`).
- **Prose / docs:** plain text, `LICENSE` / `LICENCE` / `COPYING` / `AUTHORS`.
- **Shells:** Ksh.

## Non-text renderers

`classify` routes these away from the editor (by extension, confirmed by magic
bytes so a mislabeled file still routes sensibly):

| Kind | Handling | Extensions / detection |
|---|---|---|
| Image | inline image widget — Kitty graphics with a truecolor halfblock fallback (or a placeholder if it can't decode) | `png`, `jpg`, `jpeg`, `gif`, `webp`, `bmp`, `ico`, `tiff`, `tif` + magic bytes |
| PDF | pages rasterized and shown inline via the **Kitty graphics protocol** — via [`karet-pdf`](../crates/karet-pdf) (pure-Rust [`hayro`](https://github.com/LaurenzV/hayro)); on a terminal without Kitty graphics, a message explaining the requirement | `pdf` + `%PDF-` magic |
| DOCX | OOXML converted to a standalone rendered Markdown preview by the pure-Rust `karet-docx` engine | `docx` |
| Jupyter notebook | nbformat-4 converted to a standalone rendered Markdown preview by [`karet-notebook`](../crates/karet-notebook) — code cells fenced in the notebook's language, outputs text-first (images as placeholders), tracebacks ANSI-stripped. With the `notebook-kernels` feature, `Notebook: Run All Cells` executes the notebook on its discovered Jupyter kernel (kernelspec by name, then language) and streams refreshed previews per cell; interrupt is out-of-band, restart marks outputs stale, and the file on disk is never written | `ipynb` |
| CBOR | decoded to editable [diagnostic notation](https://www.rfc-editor.org/rfc/rfc8949#section-8) text and re-encoded on save (hex view if it can't decode) — via [`karet-cbor`](../crates/karet-cbor) | `cbor` + `0xD9D9F7` self-describe tag |
| Binary | hex view | NUL byte / invalid UTF-8 in the sampled head |
| Too large | placeholder, with an "open anyway" override | larger than 10 MiB |

Image decoding uses Gamut exclusively:

| Formats | Decoder | Current scope |
|---|---|---|
| PNG (`png`) | [`gamut`](https://github.com/justin13888/gamut) | still images; every PNG colour type and bit depth, including Adam7 interlacing |
| JPEG (`jpg`, `jpeg`) | [`gamut`](https://github.com/justin13888/gamut) | baseline and progressive 8-bit JPEG, converted to the shared RGBA model |
| WebP (`webp`) | [`gamut`](https://github.com/justin13888/gamut) | VP8/VP8L still images, including alpha |
| TIFF (`tiff`, `tif`) | [`gamut`](https://github.com/justin13888/gamut) | baseline 8-bit grayscale/RGB/RGBA and palette; supported strip/tile compression modes |

The shared Kitty/halfblock raster path no longer depends on a codec library; PDF
pixels use the same built-in RGBA resampler. GIF, BMP, and ICO are still
classified as images by extension or magic bytes, but fall back to the image
placeholder because Gamut does not publish those codecs. AVIF/JPEG XL/HEIC are
not advertised yet because the published Gamut versions do not currently provide
the pure-Rust decode path karet needs (and no C `*-sys` dependency is permitted).

The **Image** and **PDF** renderers and the [SVG preview](#svg-preview) are optional,
default-on Cargo features (`images`, `pdf` and `svg` on the `karet` app;
`raster`/`images`/`svg` on `karet-fileview`, which has no `pdf` feature). Building the app with `--no-default-features` drops their heavy
dependency trees (Gamut, `hayro`, `resvg`) and routes images and PDFs to the
placeholder branch instead — see [binary-size.md](binary-size.md). Classification
(`FileKind`) is unaffected; only rendering degrades.

The 10 MiB guard is a *routing* default, not a hard limit: the too-large
placeholder offers an "open anyway" action (Enter in the TUI) that re-classifies
the file ignoring its size and opens it with the renderer its content warrants —
so a large `.cbor`, for instance, still decodes to editable diagnostic notation.
`classify_ignoring_size` is the size-independent entry point behind it.

Other office documents (`doc`/`xlsx`/…), archives (`zip`/`tar`/…), fonts, audio,
and video are given icons and labels but currently open as a binary hex view or
placeholder.

## Markdown preview

`Markdown/SVG/TSV: Toggle Preview to the Side` (`Ctrl+K V`) renders CommonMark plus GitHub
tables, task lists and strikethrough, with fenced code highlighted and
[mermaid](configuration.md#markdown) diagrams drawn. Embedded HTML maps onto the same
model through a curated subset; everything else is a deliberate non-goal recorded in
[scope.md](scope.md#markdown-preview).

`Markdown/SVG/TSV: Toggle Full-Pane Preview` (the expand button beside the eye) shows the
preview across the whole pane, hiding the source; the arrows, Page Up/Down and
Home/End scroll it, and the source stays scrolled to match. Neither typing nor
pasting edits the hidden source, but `Ctrl+S` still saves it. An open merge conflict
draws over the preview and takes the keys until it is resolved. Pressing it again returns to the side-by-side split; the eye closes the preview from
either layout.

| HTML | Renders as |
|---|---|
| `b`/`strong`, `i`/`em`, `s`/`del`/`strike`, `code`/`kbd`/`tt`/`samp` | bold, italic, struck-through, inline code |
| `a href` | a link (Ctrl/Cmd-click, OSC 8) |
| `img` | an image (below) |
| `br`, `hr` | a line break, a rule |
| `h1`–`h6`, `ul`/`ol` (`start`)/`li`, `blockquote` | their markdown equivalents |
| `p`, `div`, `center`, `section`, `picture`, … with `align="center"`/`"right"` | the enclosed blocks centred or right-aligned (code blocks and tables keep their own layout) |
| `details` / `summary` | always expanded, under a bold `▾` summary line |
| `pre` | a code block keeping its whitespace, highlighted when a `<code class="language-…">` (or `lang` attribute) names a bundled grammar |
| `table` (a line per row), `sub`/`sup`, `span`, any other tag | its text only |
| `script`, `style`, `iframe`, `object`, comments | nothing |

As in a browser, a `<p>` ends where its HTML block does, so markdown after a blank
line is not inside it; to align markdown content, wrap it in `<div align="center">`.

An image — markdown `![alt](src)` or `<img>`, whose `width`/`height` are honoured —
paints as pixels when it stands alone in its paragraph (as a
`<p align="center"><img …></p>` logo does) and is a **local, decodable** file: a
relative path to a regular file inside the workspace, in a format from the Gamut table
above, under 10 MiB and 4096×4096 pixels. It takes its native size on the terminal's
real cell size — one image pixel per screen pixel — shrinking only to fit the
preview's width, never enlarged. On a Kitty terminal (not WezTerm, Konsole or inside
tmux) it is sent once at
full resolution and drawn through unicode placeholders; elsewhere it is truecolor
half-blocks, area-averaged, two pixels a cell. Its rows are reserved from the
file's header at once; the pixels decode off the UI thread once the image is first
scrolled into view, behind a muted placeholder if that takes longer than a moment.
Decoded images share a 256 MiB budget; past it, images off screen give their pixels
back, least recently shown first. Every other image — among text, in a table, remote
(`http(s)`, never fetched), outside the workspace, or undecodable — is a chip naming
its alt text and linking to it, led by the image glyph of the configured icon style.
Ctrl/Cmd-click an image to open it in the image tab. Without the `images` feature every
image is a chip.

## SVG preview

An `.svg` file opens as text, and the two Markdown preview commands above (`Ctrl+K V`,
and the same two buttons in the tab strip) show it as a picture beside its source or
across the whole pane. The picture is the buffer as it stands, saved or not. It is drawn
by the pure-Rust [`resvg`](https://github.com/linebender/resvg) off the UI thread and at
the size of the pane, so it is as sharp as the terminal allows, up to 4,000,000 pixels
(2000×2000, say). A picture that covers more is drawn at that many and enlarged to fit.

- It fills the pane in its own proportions, on a white page as in a browser.
- While the source is not valid SVG, the last good picture stays up and the parser's
  error shows below it.
- On a Kitty terminal it is drawn through unicode placeholders; elsewhere it is truecolor
  half-blocks, two pixels a cell. Which terminals are which is as for Markdown images,
  above.
- Text is set in the fonts installed where karet's window runs.
- Nothing outside the document is read or fetched: an `<image>` naming a file or a URL is
  left out of the picture, while one embedded as a `data:` URL is drawn, up to 4096×4096
  pixels of them in total. Scripts and animation do not run.
- A document that would crash the renderer is refused as invalid source is, with the
  reason below the last good picture: a curve reaching more than 131,072 pixels from the
  picture's corner at the size it is drawn (a straight-edged shape, 16,777,216), a
  pattern whose tile is more than 4096×4096 pixels there (often a missing
  `patternUnits="userSpaceOnUse"`), layers, masks and filters that would hold more than
  1 GiB of pixels at once, or elements more than 4,096 levels deep, counting both one
  inside another and one drawn with another (a pattern filled with a pattern, say). An
  embedded SVG image's levels add to those of the document around it, and a CSS selector
  adds one for every 32 parts it has.

Without the `svg` feature an SVG file is text only. An SVG inside a Markdown document is
still a chip.

## TSV preview

A `.tsv` file opens as editable text, and the two Markdown preview commands above
(`Ctrl+K V`, and the same two buttons in the tab strip) show it as a read-only table
beside its source or across the whole pane. The table is the buffer as it stands, saved
or not.

- The first line is the header. It stays in place while the rows scroll under it.
- Each column is as wide as its longest value; nothing is cut or wrapped. A table wider
  than its pane scrolls sideways with its scrollbar, a horizontal wheel, or Shift and
  the wheel.
- The table and its source scroll together, each row level with its own line
  while word wrap is off in the source.
- Values are split at tabs and lines only, as the `text/tab-separated-values` format
  defines: quotation marks and backslashes are shown as they are. A line with fewer
  values than the others leaves its last columns empty.

CSV files have no table preview.

## Planned / not yet supported

- **Per-segment clicks on compacted folders** — a compacted `a/b/c` row toggles
  as a unit; clicking an individual segment is a future refinement.
