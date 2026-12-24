# karet-fileview

Read-only [ratatui] file-view **primitives**: a terminal image renderer (Kitty
graphics with a truecolor halfblock fallback), a hex dump for binaries, and a
graceful placeholder for oversized / undecodable files, plus the
`FileKind`/`classify`/`classify_ignoring_size`/`SIZE_GUARD` re-exports from
`karet-filetype` (all under `viewer`) to route a path to the right primitive.

It is the crate an external consumer imports to drop a file preview into their
TUI without pulling the full editor toolkit (fuzzy matching, file tree, LSP
popups). Composition — which primitive draws which `FileKind`, and how text is
highlighted — stays with the consumer: pair the `viewer::classify` result with
your own text/editor widget for code, `hex::HexView` for binaries, and
`image::ImageWidget` for pictures.

## Usage

```rust
use karet_fileview::viewer::{classify, FileKind, Placeholder};
use karet_fileview::hex::HexView;

let bytes = std::fs::read(path)?;
match classify(path, &bytes, bytes.len() as u64) {
    FileKind::Binary => { /* render HexView::new(&bytes) */ },
    FileKind::Image => { /* render image::ImageWidget (feature `raster`) */ },
    FileKind::TooLarge { .. } => { /* render Placeholder */ },
    _ => { /* your text/editor rendering */ },
}
```

## Images

Halfblock rendering is fully self-contained. For pixel-perfect output, probe the
terminal with `image::detect_protocol()` and use the Kitty escape path.

An SVG document has no pixels of its own, so it is drawn at the size it is shown at
(feature `svg`):

```rust
let svg = karet_fileview::svg::parse(&source)?;
let picture = svg.rasterize(800, 600, [255, 255, 255, 255])?; // an image::Image
```

Shapes too far outside the picture, and patterns, layers or filters needing too much
memory, make the renderer abort the process, so `rasterize` refuses them with an error.

## Features

All off by default, so a consumer that only renders hex or placeholders pulls no
codec dependencies.

- `raster` — the shared terminal-image primitives (Kitty escape + halfblock
  rendering). Enabled automatically by `images`.
- `images` — decode & render raster image **files** (adds the pure-Rust
  PNG/JPEG/WebP/TIFF codecs on top of `raster`).
- `svg` — rasterize SVG source text at any pixel size, through the pure-Rust
  [`resvg`] (adds it on top of `raster`, independently of `images`). Nothing outside
  the document is ever read or fetched.

## Notes

- Images use karet's own Kitty / halfblock backend (not `ratatui-image`).
- Built against `ratatui` 0.30 on edition 2024.

[ratatui]: https://crates.io/crates/ratatui
[`resvg`]: https://crates.io/crates/resvg
