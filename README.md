<div align="center">

<img src="crates/nami-desktop/assets/icon.png" width="64" height="64" alt="Nami" />

<h1>Nami</h1>

<p><strong>专心写作，随时回到源码。</strong></p>

<p>
  <img src="https://img.shields.io/badge/Windows-MSVC-2866bc?style=flat" alt="Windows MSVC" />
  <img src="https://img.shields.io/badge/Rust-1.89%2B-b45309?style=flat" alt="Rust 1.89+" />
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-Apache--2.0-475569?style=flat" alt="Apache License 2.0" /></a>
</p>

<p><strong>简体中文</strong> &nbsp;·&nbsp; <a href="README.en.md">English</a></p>
<p>
  <a href="#写作与编辑">功能</a> ·
  <a href="#从源码运行">快速开始</a> ·
  <a href="#常用快捷键">快捷键</a> ·
  <a href="#开发">开发</a> ·
  <a href="#许可">许可</a>
</p>

</div>

**Nami** 是一款本地优先的 Markdown 与代码编辑器。打开一个文件夹，就能在同一窗口里写文章、查阅代码、按大纲跳转。正文直接保存为本地 Markdown 文件，无需账号。

Nami 延续了 [Lume](https://github.com/sh3yee/lume) 的写作体验，从 WebView 迁移到 Rust 原生桌面界面。

## 写作与编辑

| 场景 | 在 Nami 中 |
| --- | --- |
| 写一篇长文 | 直接编辑排版后的正文，选中文字即可设置格式。按 `Ctrl+/` 查看 Markdown 源码，按 `F11` 收起周边面板。 |
| 整理技术笔记 | 在正文中编辑任务列表、表格、脚注和代码块，插入图片、数学公式与 Mermaid 图表，用 `[toc]` 生成目录。 |
| 在文档和代码之间切换 | 左侧浏览文件，中间用标签页切换文档，右侧查看大纲和统计。代码文件和代码块都支持语法高亮。 |
| 处理未保存的修改 | 关闭应用时自动保留当前标签页与未保存内容，重新打开即无缝恢复；仅在关闭单个标签页时提示是否保存。 |
| 调整阅读环境 | 明暗主题和界面样式可以分别切换。选择标准或液态玻璃样式，再调整字体和正文宽度。 |
| 分享成稿 | 导出带样式或无样式的 HTML、PNG 长图，或自动分页的 A4 PDF。 |

## 从源码运行

以下步骤适用于 Windows。请先安装 Git、Rust 1.89 或更新版本的 MSVC 工具链、Visual Studio C++ 构建工具和 Windows SDK。

```powershell
git clone https://github.com/sh3yee/nami.git
cd nami
cargo run --locked --release --bin nami -- README.md
```

首次构建完成后，Nami 会打开这份 README。试试 `Ctrl+/` 切换视图，或按 `Ctrl+P` 搜索命令。以后可以直接运行 `target\release\nami.exe`，也可以把文件路径作为参数传入。

### 主题与 Git 插件

Nami 内置 One Pro 代码主题。[示例插件](plugins/README.md)提供另外 9 套明暗配对主题，以及查看 Git 变更、暂存和提交等操作。按 `Ctrl+,` 打开偏好设置，在「插件」中管理扩展。

为兼容原有配置与会话数据，Windows 默认数据目录仍为 `%LOCALAPPDATA%\Lume`。如需隔离试用数据并指定仓库内的插件目录，可在新的 PowerShell 窗口中进入仓库根目录，运行以下命令。

```powershell
$env:LUME_DATA_DIR = Join-Path $env:TEMP "nami-demo"
$env:LUME_PLUGINS_DIR = "$PWD\plugins"
.\target\release\nami.exe
```

## 常用快捷键

| 操作 | Windows |
| --- | --- |
| 新建标签页 / 打开文件 / 保存 | `Ctrl+T` / `Ctrl+O` / `Ctrl+S` |
| 切换富文本与源码 | `Ctrl+/` |
| 查找 / 替换 | `Ctrl+F` / `Ctrl+H` |
| 命令面板 / 选择高亮语言 | `Ctrl+P` / `Ctrl+Shift+P` |
| 切换文件栏 / 大纲与统计 | `Ctrl+Shift+E` / `Ctrl+Shift+O` |
| 切换明暗主题 / 界面样式 | `Ctrl+Shift+L` / `Ctrl+Shift+G` |
| 专注模式 / 偏好设置 | `F11` / `Ctrl+,` |
| 导出文档 | `Ctrl+Alt+E` |

## 开发

- [桌面应用](crates/nami-desktop) · [渲染与编辑库](crates/nami-markdown-renderer/README.md) · [插件系统](crates/nami-plugin)
- [富文本编辑行为](docs/specs/richtext-matrix.md) · [主题规范](docs/specs/theme-spec.md) · [Markdown 测试文档](testdata/markdown)

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked --no-fail-fast
```

## 许可

Nami 采用 [Apache License 2.0](LICENSE) 开源。

感谢 [Plinth v0.0.8](https://github.com/DEEIX-AI/plinth/tree/d8c92ccb6efab8815ab42c8198036869017b3190) 的贡献者，Nami 的部分底层实现源自该项目。详见 [NOTICE](NOTICE)。
