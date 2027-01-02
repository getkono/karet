# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.9.0](https://github.com/getkono/karet/compare/karet-vcs-v0.8.0...karet-vcs-v0.9.0) - 2027-01-02

### Fixed

- *(session)* stop inline blame from raising error notifications and keep the underlying Git error
- *(vcs)* open SHA-256 Git repositories

### Other

- keep environment-supplied git config out of the commands karet starts ([#888](https://github.com/getkono/karet/pull/888))
- keep environment-supplied git config out of fixtures ([#886](https://github.com/getkono/karet/pull/886))
- *(github,session,vcs)* move test modules to the end of their files
- float the Rust toolchains and check the MSRV on every pull request ([#840](https://github.com/getkono/karet/pull/840))

## [0.8.0](https://github.com/getkono/karet/compare/karet-vcs-v0.7.1...karet-vcs-v0.8.0) - 2026-11-14

### Other

- *(vcs)* [**breaking**] one commit entry point, one subprocess module, derived short hash ([#781](https://github.com/getkono/karet/pull/781))
- *(filetype)* share one binary sniffer with diff and search ([#770](https://github.com/getkono/karet/pull/770))
- *(vcs)* [**breaking**] drop the unused karet-core dependency ([#758](https://github.com/getkono/karet/pull/758))
- unify the remote-URL parser in karet-vcs ([#705](https://github.com/getkono/karet/pull/705))
- correct drifted prose in protocol, VCS, seam and widget crates ([#690](https://github.com/getkono/karet/pull/690))
- remove duplicated framing, git command setup and dead items in unpublished crates ([#669](https://github.com/getkono/karet/pull/669))
- make karet-vcs and karet-github tests isolated and non-vacuous ([#659](https://github.com/getkono/karet/pull/659))
- deflake the LSP companion launch and hook-tree reaping tests ([#462](https://github.com/getkono/karet/pull/462))

## [0.6.1](https://github.com/getkono/karet/compare/karet-vcs-v0.6.0...karet-vcs-v0.6.1) - 2026-09-01

### Added

- *(vcs)* let a running commit be cancelled
- *(vcs)* stream a commit's hook output line by line
- *(vcs)* keep binary payloads out of the staged diff

### Fixed

- *(scm)* close the defects an independent review of the branch found

## [0.6.0](https://github.com/getkono/karet/compare/karet-vcs-v0.5.0...karet-vcs-v0.6.0) - 2026-08-29

### Added

- *(vcs)* tags, cherry-pick, revert, rebase, reset, detached checkout
- *(vcs)* distinguish a copied file from a renamed one

### Other

- *(vcs)* pin interactive rebase against a shell-hostile repository path
- Merge remote-tracking branch 'origin/feat/git-graph-ui' into feat/git-graph-extras
- *(vcs)* pin that hostile revisions and tag names cannot reach git

## [0.4.0](https://github.com/getkono/karet/compare/karet-vcs-v0.2.2...karet-vcs-v0.4.0) - 2026-08-06

### Added

- *(scm)* add dedicated merge conflict view
- *(karet-vcs)* expose the repository worktree root
- *(vcs)* expose the staged diff as a unified patch

### Fixed

- *(vcs)* tolerate gone upstream refs
- *(karet)* complete nested repository status

### Other

- Merge branch 'master' into series/16-feat-107-explorer-repo-status
- Merge remote-tracking branch 'origin/master' into feat/github
- release
- *(engines)* move oversized unit suites into modules
- Merge pull request #71 from getkono/feat/46-aicommit-integration

## [0.2.1](https://github.com/getkono/karet/compare/karet-vcs-v0.2.0...karet-vcs-v0.2.1) - 2026-07-09

### Added

- *(karet-vcs)* range, merge-base, and upstream diff primitives
- *(karet-session)* lazy GitHub commit-verification behind default 'github' feature
- *(karet-vcs)* commit-vs-parent diff and path-scoped file history
- *(karet-vcs)* rich CommitDetail + signature extraction

## [0.2.0](https://github.com/getkono/karet/compare/karet-vcs-v0.1.0...karet-vcs-v0.2.0) - 2026-07-04

### Added

- *(vcs)* capture commit parents for DAG rendering
- *(app)* remember diff layout for new diffs
- *(vcs,session)* incremental commit-log reconciliation on ref change
- *(karet-vcs)* expose paginated commit log

## [0.1.0](https://github.com/getkono/karet/releases/tag/karet-vcs-v0.1.0) - 2026-07-02

### Added

- *(vcs)* add optional git2 staging backend
- *(vcs)* expose git metadata dirs for watching
- *(vcs)* report conflicts and list files in new untracked dirs
- *(karet-vcs)* gix-backed discovery, selection & change enumeration
- implement core API and introduce session backend

### Fixed

- *(vcs)* always detect staged renames and keep status merge-robust
- resolve relative pathspec against current directory

### Other

- apply diff-resilient rustfmt (cargo +nightly fmt)
- *(vcs,session)* cover linked-worktree staging and fs-event refresh
- document the karet diff viewer; correct karet-diff/karet-vcs READMEs
- update CI and documentation for workspace
