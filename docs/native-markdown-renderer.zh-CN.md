# Lume 纯 Rust 原生引擎架构方案

本仓库承载 **Lume** 向纯 Rust 桌面端迁移的核心底座：第一阶段聚焦 Markdown 所见即所得（WYSIWYG）渲染与编辑链路，同时保留面向后续桌面壳层迁移（菜单、弹窗、标签页、工作区文件管理）的无业务耦合基础层。

## 分层架构

| 层级 | Crate | 核心职责 |
| --- | --- | --- |
| 对外门面与示例宿主 | `lume-markdown-renderer` | 统一封装 `MarkdownRenderer` / `MarkdownEditor` / `MarkdownStyle` 与 Windows 原生示例 `viewer` |
| 富文本编辑内核 | `lume-richtext` | 无窗口编辑会话、块级缓存排版 `Laid`、坐标 ↔ 原文映射、表格/列表/围栏命令、输入规则、装饰层与剪贴板规划 |
| Markdown 解析与排版 | `lume-markdown`、`lume-typeset`、`lume-syntax` | CommonMark/GFM/公式/Mermaid/HTML/YAML 解析、SourceMap 映射、局部增量重解析、语法高亮与图元排版 |
| 原生渲染与声明式 UI | `lume-render`、`lume-cpui`、`lume-theme` | `swash` 字形光栅化、CPU 画布合成（Windows `softbuffer` / macOS `IOSurface`）、基于 `taffy` Flexbox 的声明式 UI 层、主题与排版模型 |
| 文本与基础支撑 | `lume-core`、`lume-backend`、`lume-emoji`、`lume-i18n` | Rope 位置换算、选区、事务与撤销栈、跨平台原子文件保存、Emoji 切分规则与 Fluent 双语资源 |

## 阶段演进路线

1. **阶段一：纯 Rust 渲染与 WYSIWYG 核心（当前阶段）**
   - 独立完成 Markdown 渲染与原生编辑（中文 IME、拖选、格式化、撤销/重做、保留 BOM 与行尾的原子保存）。
   - 继续在 `lume-markdown-renderer` 中补齐表格多格选区与退表行为、富文本/智能粘贴、对象原位编辑（图片/链接/公式/代码块/HTML/脚注）、查找替换装饰层与源码视图切换，并补全自动化测试。
2. **阶段二：桌面壳层与交互组件逐步纯 Rust 化（后续迁移）**
   - 基于 `lume-cpui` 构建 Lume 专属菜单、悬浮工具栏、弹窗、标签栏、侧边栏大纲与文件树。
   - 基于 `lume-backend` 与 `lume-theme` 接入多文档工作区、自动保存/草稿恢复与可持久化主题/偏好设置。
