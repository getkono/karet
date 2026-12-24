# Binary size & the lean build

The `karet` app gates its optional media/document renderers behind default-on
Cargo features so a build can drop their dependency trees (issue #23):

- **`images`** pulls the pure-Rust [`gamut`](https://crates.io/crates/gamut)
  PNG/JPEG/WebP/TIFF codecs. The shared halfblock resampler is internal, so the
  standalone `raster` feature pulls no codec library. Gamut fully replaces the
  app's direct `image` dependency; `hayro` currently brings its own transitive
  `image` dependency when `pdf` is enabled.
- **`svg`** pulls the pure-Rust [`resvg`](https://crates.io/crates/resvg) to preview
  SVG files: its parser (`usvg`), rasterizer (`tiny-skia`), text stack (`fontdb`,
  `harfrust`, `skrifa`) and decoders for the images a document embeds. Fonts are read
  from the system by `fontdb` itself, with no system library. It implies `images`, whose
  Kitty painter shows the picture.
- **`pdf`** pulls [`karet-pdf`] → [`hayro`], a pure-Rust PDF interpreter/renderer
  (`hayro_interpret`, `hayro_syntax`, `vello_cpu`, and the `skrifa`/`read-fonts`
  font stack).
- **`docx`** pulls [`karet-docx`] → the deflate-only `zip` + `quick-xml` (a much
  smaller, pure-Rust tree than the two above; gated for consistency and issue #21's
  lean story rather than for its weight).
- **`notebook`** pulls [`karet-notebook`] → nothing beyond the already-present
  serde/serde_json (gated for consistency; nearly weightless).
- **`notebook-kernels`** adds the Jupyter wire stack: pure-Rust `zeromq`
  (ZMTP), `jupyter-protocol`, and `hmac` over the workspace `sha2`.
- **`aicommit`** enables `karet-session/aicommit`, pulling `aicommit-core` and
  `agent-text`'s `claude-code`/`codex` adapters — prompt building and two
  process drivers, over the already-present tokio/serde (light, and pure-Rust:
  the adapters drive local executables over pipes, with no network stack). Off,
  the commit box reports that the build has no AI support rather than offering a
  key that cannot work.

- **`terminal`** pulls the integrated terminal: `portable-pty` (pure-Rust PTY
  handling over `libc`/`nix` on Unix and the ConPTY APIs on Windows) and
  `alacritty_terminal` (the VT emulator, with its `serde` default off). Neither
  links a system C library — `cargo tree -p karet -e normal -i portable-pty`
  shows only OS-syscall shims beneath them. Tasks run in the terminal, so it
  also brings `regex` for their problem matchers. Off, the terminal commands and
  Tasks: Run Task report that the build has no terminal.

All are **on by default**, so the shipped binary is unchanged. A
`--no-default-features` build compiles them all out; a disabled file type falls
through to the existing placeholder ("Image preview unavailable" / "PDF
document" / "DOCX rendering is not available yet"), and an SVG file stays text.
See `mise run build-lean`, which `mise run verify` runs.

## The `mermaid` feature

`mermaid` (default-on) pulls the pure-Rust `merman` parse/layout engine via
`karet-markdown`'s `mermaid` feature to render diagram fences in the markdown
preview; `--no-default-features` drops it with the rest.

## How to reproduce

```bash
# Full (default) vs lean release binaries
cargo build --release -p karet
cargo build --release -p karet --no-default-features

# Dependency closures
cargo tree -p karet -e normal
cargo tree -p karet --no-default-features -e normal
cargo tree -p karet -e normal -i hayro   # present by default, absent when lean
cargo tree -p karet -e normal -i image

# Code-size breakdown
cargo bloat --release -p karet --crates
cargo bloat --release -p karet --no-default-features --crates
```

## Historical measurements (pre-Gamut)

Measured on macOS (aarch64-apple-darwin), release profile, `karet` at 0.2.1,
when only the image and PDF renderers were gated and before the Gamut migration.
They are kept as a record of that change, not as current figures; reproduce the
commands above for the current numbers.

### Compiled binary size

| binary            | default (all on) | lean (`--no-default-features`) | delta            |
| ----------------- | ---------------: | -----------------------------: | ---------------- |
| stripped          |         41.19 MB |                       34.44 MB | −6.75 MB (−16 %) |
| unstripped        |         45.79 MB |                       37.55 MB | −8.24 MB (−18 %) |
| `.text` (from bloat) |        13.7 MiB |                        9.6 MiB | −4.1 MiB (−30 %) |

The top `.text` contributors that disappear in the lean build are exactly the
media crates: `image` (~506 KiB), `hayro_interpret` (~514 KiB), `hayro_syntax`
(~357 KiB), `skrifa` (~318 KiB), plus `karet-fileview`'s raster code.

### Dependency closure

| build   | normal deps (`cargo tree -e normal`, unique) |
| ------- | -------------------------------------------: |
| default |                                          506 |
| lean    |                                          419 |

**87 crates** drop out — the whole `hayro`/`vello_cpu`/font tree (`hayro-*`,
`vello_common`, `vello_cpu`, `skrifa`, `read-fonts`, `font-types`, `kurbo`,
`peniko`, `moxcms`, `pxfm`…) and the image codec closure. These historical
measurements predate the Gamut migration; reproduce the commands above for the
current exact dependency delta.

### Runtime load

Startup RSS ("maximum resident set size", via `/usr/bin/time -l karet
--version`) is a proxy for the load footprint before a document is opened:

| build   | max RSS |
| ------- | ------: |
| default | 8.55 MB |
| lean    | 8.08 MB |

The startup delta is modest (~475 KB) because `--version` never rasterizes
anything; the win is the ~6–8 MB smaller on-disk/mmapped image and the codec
data those crates would otherwise map in on first use.

## Conclusion

Gating the optional features lets a lean build drop their dependency trees at
zero cost to the default experience — a clear win for a regularly-launched TUI.
The historical measurements do **not** justify the daemon split the
issue floats as a fallback: the remaining footprint is dominated by unavoidable
core deps (`std`, `gix`, `rustls`/`reqwest`, `regex`), not by anything a
process boundary would shed. Reassess if additional heavy, optional subsystems
land — they should follow this same feature-gated pattern (as the lightweight
DOCX→markdown reader, issue #21, since has).

[`karet-pdf`]: ../crates/karet-pdf
[`karet-docx`]: ../crates/karet-docx
[`karet-notebook`]: ../crates/karet-notebook
[`hayro`]: https://crates.io/crates/hayro
