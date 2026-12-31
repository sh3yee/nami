# Nami Rust Workspace Conventions

This file defines the collaboration, architecture, and verification guidelines for human and AI contributors working in this Lume pure-Rust Markdown engine workspace.

## Workspace Architecture

All crates in this repository belong to the `lume-*` pure-Rust architecture:

- **Desktop Application**: `crates/nami-desktop` (formal standalone `nami` desktop binary with Liquid Glass 3-pane shell, Spotlight palette, Code Editor, Apple Preferences, File CRUD, Export, and embedded app icon).
- **Public Facade**: `crates/nami-markdown-renderer` (pure embeddable `MarkdownRenderer` / `MarkdownEditor` / `export` API, free of `winit`).
- **Plugin System**: `crates/nami-plugin` (manifest loader and contribution registry for decoupled Theme Packs & Tool Plugins; sample packages under `plugins/`).
- **Rich-Text & Markdown Engine**: `lume-richtext`, `lume-typeset`, `lume-markdown`, `lume-syntax`, `lume-core`.
- **Native Rendering & UI Foundation**: `lume-render`, `lume-cpui`, `lume-theme`, `lume-emoji`, `lume-i18n`.
- **Filesystem Backend**: `lume-backend` (cross-platform atomic file operations reserved for Lume's workspace/menu migration).

Keep boundaries strict:
- Core engine crates (`lume-core`, `lume-markdown`, `lume-richtext`, `lume-typeset`, `lume-theme`, `lume-syntax`, `lume-backend`, `lume-plugin`, `lume-markdown-renderer`) must remain free of desktop windowing dependencies (`winit`).
- Host examples and downstream apps should import through `lume-markdown-renderer` (or `lume-cpui` / `lume-backend` when building desktop chrome) without leaking internal implementation details unnecessarily.

## Conventions

- **Bilingual Fluent strings**: User-facing strings in `crates/nami-i18n/locales/en-US/` and `crates/nami-i18n/locales/zh-CN/` must stay strictly synchronized across keys and arguments, and every key must be referenced by `t!(...)` (enforced by `lume-i18n` tests).
- **Lints & Safety**: Workspace denies `unsafe_code` by default (except explicitly scoped modules with `SAFETY` comments) and warns on `missing_docs`, broken intra-doc links, and `clippy::todo` / `dbg_macro`.
- **Rich-Text Behavioral Contracts**: Consult `docs/specs/richtext-matrix.md` before changing editing semantics.

## Verification

Run local checks before committing or pushing:

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
```

For user-facing editing, rendering, overlay, clipboard, or interaction features in `lume-markdown-renderer` / `lume-desktop`, also run live Windows desktop acceptance testing via the project skill `.agents/skills/lume-gui-verify/SKILL.md` (build Release `nami.exe`, drive real non-intrusive input interactions, verify saved Markdown bytes, and visually inspect captured screenshots) before considering the feature accepted.
