# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.8.1](https://github.com/getkono/karet/compare/karet-pdf-v0.8.0...karet-pdf-v0.8.1) - 2026-12-13

### Other

- float the Rust toolchains and check the MSRV on every pull request ([#840](https://github.com/getkono/karet/pull/840))

## [0.8.0](https://github.com/getkono/karet/compare/karet-pdf-v0.7.1...karet-pdf-v0.8.0) - 2026-11-14

### Fixed

- *(pdf)* bound render_page output to a side and pixel budget ([#743](https://github.com/getkono/karet/pull/743))

### Other

- [**breaking**] tighten small-engine surfaces (text, filetype, pdf, search, notebook, markdown, xtask) ([#809](https://github.com/getkono/karet/pull/809))
- correct drifted prose and doc comments in the leaf engine crates ([#692](https://github.com/getkono/karet/pull/692))
- pin cbor, docx, notebook and pdf edge cases ([#643](https://github.com/getkono/karet/pull/643))
