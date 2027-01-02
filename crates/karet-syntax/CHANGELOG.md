# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.9.0](https://github.com/getkono/karet/compare/karet-syntax-v0.8.0...karet-syntax-v0.9.0) - 2027-01-02

### Added

- *(syntax)* add constants, variants, bodiless functions and impls to the Rust outline ([#898](https://github.com/getkono/karet/pull/898))
- highlight and format Pkl files ([#885](https://github.com/getkono/karet/pull/885))
- *(session,app)* detect a file's indentation on open and switch it in the status bar

### Fixed

- *(syntax)* colour module names in Elixir and the other grammars that mark them ([#908](https://github.com/getkono/karet/pull/908))
- *(treesitter)* give Ruby locals, parameters and visibility words their own token ([#905](https://github.com/getkono/karet/pull/905))
- *(treesitter)* give keys, pseudo-classes, constants and keywords their own token ([#902](https://github.com/getkono/karet/pull/902))
- *(syntax)* [**breaking**] colour function, constant and class names in C, JavaScript and Python ([#901](https://github.com/getkono/karet/pull/901))
- *(treesitter)* complete TypeScript and TSX highlighting ([#899](https://github.com/getkono/karet/pull/899))
- *(treesitter)* complete C++ highlighting and mark std names ([#893](https://github.com/getkono/karet/pull/893))

### Other

- float the Rust toolchains and check the MSRV on every pull request ([#840](https://github.com/getkono/karet/pull/840))

## [0.8.0](https://github.com/getkono/karet/compare/karet-syntax-v0.7.1...karet-syntax-v0.8.0) - 2026-11-14

### Added

- fold commands and per-language fold queries ([#505](https://github.com/getkono/karet/pull/505))
- auto-indent from tree-sitter indent queries ([#469](https://github.com/getkono/karet/pull/469))

### Fixed

- *(syntax)* keep doc-comment example symbols out of the layered outline ([#824](https://github.com/getkono/karet/pull/824))
- *(syntax)* leave comment lines out of the file indent step ([#491](https://github.com/getkono/karet/pull/491))
- *(syntax)* ignore string and comment lines when finding a block's body indent ([#482](https://github.com/getkono/karet/pull/482))

### Other

- *(syntax,text,treesitter)* [**breaking**] name shared vocabulary only from karet-core ([#806](https://github.com/getkono/karet/pull/806))
- *(treesitter)* [**breaking**] make LanguageId unforgeable and name grammars by typed constants ([#796](https://github.com/getkono/karet/pull/796))
- *(app)* split the app's god-structs and give terminal capabilities one model ([#744](https://github.com/getkono/karet/pull/744))
- *(syntax)* [**breaking**] move the colour-literal scanner into the app ([#722](https://github.com/getkono/karet/pull/722))
- remove duplicated helpers and dead code in the leaf engine crates ([#717](https://github.com/getkono/karet/pull/717))
- *(syntax)* move the GFM table finder into karet-syntax ([#700](https://github.com/getkono/karet/pull/700))
- *(editor)* drop the karet-syntax dependency by moving SemanticBlock(s) into karet-core ([#662](https://github.com/getkono/karet/pull/662))
- tighten karet-treesitter and karet-syntax assertions ([#653](https://github.com/getkono/karet/pull/653))
- incremental highlighting via changed_ranges ([#490](https://github.com/getkono/karet/pull/490))

## [0.6.0](https://github.com/getkono/karet/compare/karet-syntax-v0.5.0...karet-syntax-v0.6.0) - 2026-08-29

### Added

- *(syntax)* detect color literals for inline swatches
- *(syntax)* expose codetag occurrences, not just their tint

### Other

- point shadowed crate readmes at their local files

## [0.4.0](https://github.com/getkono/karet/compare/karet-syntax-v0.3.0...karet-syntax-v0.4.0) - 2026-08-06

### Added

- *(karet)* explain manual language-server requirements
- *(karet)* report existing application logs
- *(karet)* persist application diagnostics
- *(lsp)* manage shared language server toolchains
- *(treesitter)* add LaTeX syntax support

### Other

- Merge pull request #166 from getkono/feat/inline-macros-152
- Merge pull request #165 from getkono/feat/config-language-outlines-137
- Merge pull request #164 from getkono/feat/layered-web-outlines-133
- Merge pull request #163 from getkono/feat/programming-language-outlines-132
- Merge pull request #162 from getkono/feat/shell-language-outlines-135
- Merge pull request #161 from getkono/feat/document-markup-outlines-138
- Merge pull request #160 from getkono/feat/build-language-outlines-136
- Merge pull request #159 from getkono/feat/query-schema-outlines-134
- Merge pull request #158 from getkono/feat/treesitter-outline-fallback-131
- *(readme)* capture the hero image from the real app
- *(readme)* add deterministic hero artwork
- unify pre-push and workflow checks
- *(lsp)* document server manager controls
- document the external LaTeX workflow
- explain optional spell checking

## [0.3.0](https://github.com/getkono/karet/compare/karet-syntax-v0.2.2...karet-syntax-v0.3.0) - 2026-07-19

### Added

- *(karet-syntax)* derive semantic block hierarchies
- *(karet-syntax)* detect semantic comment blocks

### Other

- *(config)* document semantic sticky scroll

## [0.2.2](https://github.com/getkono/karet/compare/karet-syntax-v0.2.1...karet-syntax-v0.2.2) - 2026-07-10

### Added

- *(karet-syntax)* translate highlight spans across an edit
- *(karet-syntax)* highlight injected languages across layers

### Other

- Merge branch 'master' into feat/53-markdown-preview
- pin Rust toolchains to exact versions
- *(karet-syntax)* use `?` for the dotted-capture fallback
- describe language injection across the crate docs

## [0.2.1](https://github.com/getkono/karet/compare/karet-syntax-v0.2.0...karet-syntax-v0.2.1) - 2026-07-09

### Other

- *(readme)* refresh karet positioning
- restructure design principles and testing guidance

## [0.2.0](https://github.com/getkono/karet/compare/karet-syntax-v0.1.0...karet-syntax-v0.2.0) - 2026-07-04

### Added

- *(editor,session,app)* render + toggle code folds
- *(syntax)* language-agnostic tree-sitter fold regions

## [0.1.0](https://github.com/getkono/karet/releases/tag/karet-syntax-v0.1.0) - 2026-07-02

### Added

- *(filetype)* add karet-filetype crate for file-type metadata
- *(karet-syntax)* tree-sitter highlighter (single-parse, no tree-sitter-highlight)
- implement core API and introduce session backend

### Other

- *(release)* publish karet-fileview and its dependency chain
- *(release)* automate releases, enforce conventional commits, document versioning
- apply diff-resilient rustfmt (cargo +nightly fmt)
- document the karet diff viewer; correct karet-diff/karet-vcs READMEs
- add MSRV section to README
- update CI and documentation for workspace
- initialize project
