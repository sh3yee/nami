<div align="center">

<img src="crates/nami-desktop/assets/icon.png" width="64" height="64" alt="Nami" />

<h1>Nami</h1>

<p><strong>Write in context. Switch to Markdown whenever you need it.</strong></p>

<p>
  <img src="https://img.shields.io/badge/Windows-MSVC-2866bc?style=flat" alt="Windows MSVC" />
  <img src="https://img.shields.io/badge/Rust-1.89%2B-b45309?style=flat" alt="Rust 1.89+" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache--2.0-475569?style=flat" alt="Apache License 2.0" /></a>
</p>

<p><a href="README.md">简体中文</a> &nbsp;·&nbsp; <strong>English</strong></p>
<p>
  <a href="#writing-and-editing">Features</a> ·
  <a href="#run-from-source">Quick start</a> ·
  <a href="#keyboard-shortcuts">Shortcuts</a> ·
  <a href="#development">Development</a> ·
  <a href="#licensing">Licensing</a>
</p>

</div>

**Nami** is a local-first Markdown and code editor. Open a folder to write, browse source files, and navigate long documents by heading in one window. Nami saves your writing as local Markdown files. No account required.

Nami brings the writing experience of [Lume](https://github.com/sh3yee/lume) from a WebView to a native Rust desktop application.

## Writing and editing

| Task | How Nami helps |
| --- | --- |
| Write a long document | Edit formatted text directly and select a passage to bring up formatting tools. Press `Ctrl+/` to inspect the Markdown or `F11` to hide the surrounding panels. |
| Keep technical notes | Work with task lists, tables, footnotes, and code blocks. Add images, math, and Mermaid diagrams. Insert `[toc]` to generate a table of contents. |
| Work across files | Browse files on the left, switch tabs in the center, and follow the outline and document statistics on the right. Syntax highlighting works in code files and fenced blocks. |
| Unsaved edits & session restore | Closing the app preserves all open tabs and unsaved edits and restores them automatically on relaunch; closing an individual tab prompts whether to save. |
| Set up your workspace | Choose light or dark mode independently of the standard and Liquid Glass interface styles. Adjust the font and writing width. |
| Share a document | Export styled or unstyled HTML, a full-length PNG, or a PDF paginated for A4 paper. |

## Run from source

These instructions target Windows. Install Git, Rust 1.89 or later with the MSVC toolchain, Visual Studio C++ Build Tools, and the Windows SDK.

```powershell
git clone https://github.com/sh3yee/nami.git
cd nami
cargo run --locked --release --bin nami -- README.en.md
```

This opens the English README in Nami. Press `Ctrl+/` to switch views or `Ctrl+P` to search commands. After the build, you can run `target\release\nami.exe` directly with an optional file path.

### Themes and Git integration

Nami includes the One Pro code theme. The [sample plugins](plugins/README.md) add nine more themes with light and dark variants, plus Git tools for reviewing, staging, and committing changes. Press `Ctrl+,` and open **Plugins** to manage them.

Nami keeps the Windows data directory at `%LOCALAPPDATA%\Lume` so existing preferences and sessions remain available. To try Nami with separate data and the repository’s plugins, open a new PowerShell session in the repository root and run the following commands.

```powershell
$env:LUME_DATA_DIR = Join-Path $env:TEMP "nami-demo"
$env:LUME_PLUGINS_DIR = "$PWD\plugins"
.\target\release\nami.exe
```

## Keyboard shortcuts

| Action | Windows |
| --- | --- |
| New tab / Open file / Save | `Ctrl+T` / `Ctrl+O` / `Ctrl+S` |
| Toggle formatted and source views | `Ctrl+/` |
| Find / Replace | `Ctrl+F` / `Ctrl+H` |
| Command palette / Select syntax language | `Ctrl+P` / `Ctrl+Shift+P` |
| Toggle file explorer / Outline and statistics | `Ctrl+Shift+E` / `Ctrl+Shift+O` |
| Toggle light and dark mode / Interface style | `Ctrl+Shift+L` / `Ctrl+Shift+G` |
| Focus mode / Preferences | `F11` / `Ctrl+,` |
| Export document | `Ctrl+Alt+E` |

## Development

- [Desktop app](crates/nami-desktop) · [Rendering and editing library](crates/nami-markdown-renderer/README.md) · [Plugin system](crates/nami-plugin)
- [Rich-text editing behavior](docs/specs/richtext-matrix.md) · [Theme specification](docs/specs/theme-spec.md) · [Markdown test documents](testdata/markdown)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked --no-fail-fast
```

## Licensing

Nami is licensed under the [Apache License 2.0](LICENSE).

Thanks to the contributors of [Plinth v0.0.8](https://github.com/DEEIX-AI/plinth/tree/d8c92ccb6efab8815ab42c8198036869017b3190), whose work forms part of Nami’s core. See [NOTICE](NOTICE) for details.
