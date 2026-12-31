# Lume 官方扩展插件包（基于 `lume-plugin`）

本目录提供两个开箱即用的纯 Rust 解耦外部插件包，实现 **主题包** 与 **Git 工作流** 的完整扩展链路（Lume 核心不包含任何 Git 逻辑或多余内置主题）。

## 插件清单

| 目录 | 插件 ID | 类型 | 贡献能力 |
| --- | --- | --- | --- |
| `nami-theme-pack/` | `lume.theme.pack` | `theme` | 9 套深浅自动配对语法主题（`Apple Xcode`、`Catppuccin`、`Tokyo Night`、`Vitesse`、`GitHub`、`Rosé Pine`、`Nord`、`Dracula`、`Gruvbox`），搭配核心内置 `One Pro` 组成完整 10 套 Lume 主题体系 |
| `nami-git-workflow/` | `lume.tool.git` | `tool` | 状态栏实时分支徽章（`⎇ main`）、左侧浮岛声明式「源代码管理」面板（快捷操作 / 提交信息输入 / 变更列表及行级 `+`/`-` 暂存 / 最近提交 / 分支切换）以及 6 条 Spotlight 命令 |

## 加载方式

- **自动发现**：直接运行 `nami.exe` 会按优先级自动扫描用户插件目录（`%LOCALAPPDATA%\Lume\plugins`）以及可执行文件同级或仓库根目录下的 `plugins/`，无需手动配置环境变量。
- **自定义目录**：可通过环境变量 `LUME_PLUGINS_DIR` 指定独立插件目录，或在 **偏好设置 → 插件** 中单独启用/禁用或重新扫描插件。
