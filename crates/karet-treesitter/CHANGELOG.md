# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.9.0](https://github.com/getkono/karet/compare/karet-treesitter-v0.8.0...karet-treesitter-v0.9.0) - 2027-01-02

### Added

- *(syntax)* add constants, variants, bodiless functions and impls to the Rust outline ([#898](https://github.com/getkono/karet/pull/898))
- highlight and format Pkl files ([#885](https://github.com/getkono/karet/pull/885))

### Fixed

- *(syntax)* colour module names in Elixir and the other grammars that mark them ([#908](https://github.com/getkono/karet/pull/908))
- *(treesitter)* give Ruby locals, parameters and visibility words their own token ([#905](https://github.com/getkono/karet/pull/905))
- *(treesitter)* give keys, pseudo-classes, constants and keywords their own token ([#902](https://github.com/getkono/karet/pull/902))
- *(syntax)* [**breaking**] colour function, constant and class names in C, JavaScript and Python ([#901](https://github.com/getkono/karet/pull/901))
- *(treesitter)* complete TypeScript and TSX highlighting ([#899](https://github.com/getkono/karet/pull/899))
- *(treesitter)* complete C++ highlighting and mark std names ([#893](https://github.com/getkono/karet/pull/893))

### Other

- float the Rust toolchains and check the MSRV on every pull request ([#840](https://github.com/getkono/karet/pull/840))

## [0.8.0](https://github.com/getkono/karet/compare/karet-treesitter-v0.7.1...karet-treesitter-v0.8.0) - 2026-11-14

### Added

- *(seam)* C, C++ and Java mappings with unread-lens state ([#620](https://github.com/getkono/karet/pull/620))
- fold commands and per-language fold queries ([#505](https://github.com/getkono/karet/pull/505))
- auto-indent from tree-sitter indent queries ([#469](https://github.com/getkono/karet/pull/469))
- expand and shrink selection along the syntax tree ([#450](https://github.com/getkono/karet/pull/450))
- toggle line and block comments ([#398](https://github.com/getkono/karet/pull/398))

### Fixed

- *(syntax)* keep doc-comment example symbols out of the layered outline ([#824](https://github.com/getkono/karet/pull/824))
- *(treesitter)* measure rustdoc indented doctests past the shared doc indent ([#825](https://github.com/getkono/karet/pull/825))
- *(treesitter)* highlight rustdoc doctest fences named by attributes alone ([#819](https://github.com/getkono/karet/pull/819))
- *(treesitter)* reparse without a prior edit as a cold parse ([#751](https://github.com/getkono/karet/pull/751))

### Other

- *(syntax,text,treesitter)* [**breaking**] name shared vocabulary only from karet-core ([#806](https://github.com/getkono/karet/pull/806))
- *(treesitter)* [**breaking**] make LanguageId unforgeable and name grammars by typed constants ([#796](https://github.com/getkono/karet/pull/796))
- *(core)* [**breaking**] trim karet-core to shared vocabulary and make its constructors honest ([#785](https://github.com/getkono/karet/pull/785))
- remove duplicated helpers and dead code in the leaf engine crates ([#717](https://github.com/getkono/karet/pull/717))
- *(core)* move shift_span and merge_spans into karet-core ([#702](https://github.com/getkono/karet/pull/702))
- correct drifted prose and doc comments in the leaf engine crates ([#692](https://github.com/getkono/karet/pull/692))
- run tests under the feature subsets CI only checked ([#674](https://github.com/getkono/karet/pull/674))
- tighten karet-treesitter and karet-syntax assertions ([#653](https://github.com/getkono/karet/pull/653))
- incremental highlighting via changed_ranges ([#490](https://github.com/getkono/karet/pull/490))

## [0.6.0](https://github.com/getkono/karet/compare/karet-treesitter-v0.5.0...karet-treesitter-v0.6.0) - 2026-08-29

### Added

- *(treesitter)* extend graphql injection to typescript and marker templates

### Other

- Merge remote-tracking branch 'origin/master' into feat/seam-view
- justify the remaining bare allows

## [0.4.0](https://github.com/getkono/karet/compare/karet-treesitter-v0.3.0...karet-treesitter-v0.4.0) - 2026-08-06

### Added

- *(editor)* add semantic inline macros
- *(outline)* support structured data formats
- *(outline)* add layered web languages
- *(outline)* support programming languages
- *(outline)* support shell languages
- *(outline)* support document markup formats
- *(outline)* support build languages
- *(outline)* support query and schema languages
- *(outline)* add tree-sitter symbol fallback
- *(syntax)* add modern language grammars
- *(treesitter)* add LaTeX syntax support

### Other

- *(language)* decouple file type identities

## [0.3.0](https://github.com/getkono/karet/compare/karet-treesitter-v0.2.2...karet-treesitter-v0.3.0) - 2026-07-19

### Added

- *(karet-treesitter)* expose semantic structure queries
- *(karet-treesitter)* expose syntax-error line ranges

### Other

- *(engines)* move oversized unit suites into modules
- *(config)* document semantic sticky scroll

## [0.2.2](https://github.com/getkono/karet/compare/karet-treesitter-v0.2.1...karet-treesitter-v0.2.2) - 2026-07-10

### Added

- *(karet-treesitter)* inject markdown into Rust doc comments
- *(karet-treesitter)* layered parsing of injected languages
- *(karet-treesitter)* injection query registry and language-name resolver

### Other

- describe language injection across the crate docs
- *(karet-treesitter)* build the line index once per layered parse
- *(karet-treesitter)* expand injected layers breadth-first

## [0.2.0](https://github.com/getkono/karet/compare/karet-treesitter-v0.1.0...karet-treesitter-v0.2.0) - 2026-07-04

### Added

- *(syntax)* language-agnostic tree-sitter fold regions

## [0.1.0](https://github.com/getkono/karet/releases/tag/karet-treesitter-v0.1.0) - 2026-07-02

### Added

- *(filetype)* add karet-filetype crate for file-type metadata
- *(session)* wire live document store with undo/redo and fs watching
- *(karet-treesitter)* parse host + grammar registry + extension detection
- implement core API and introduce session backend

### Other

- apply diff-resilient rustfmt (cargo +nightly fmt)
- update CI and documentation for workspace
