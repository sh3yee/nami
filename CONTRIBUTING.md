# 提交指南

在仓库根目录运行一次下列命令，每次重新克隆后需要再次启用。已有自定义 Git 钩子时，请先用 `git config --show-origin --get core.hooksPath` 查看现有配置。

```powershell
git config --local core.hooksPath .githooks
```

钩子使用 Bash、Git、Perl 和 rustfmt。Windows 上 Git for Windows 自带 Bash 和 Perl，可直接在 PowerShell 中提交。缺少 rustfmt 时运行 `rustup component add rustfmt`。

## 提交信息

首行使用 `类型: 中文描述`，英文冒号后留一个空格。类型后不能加括号作用域或感叹号。描述至少包含一个汉字。标题描述和正文只允许汉字、数字、标点和空格，正文可另起一段。

```text
feat: 支持跨单元格选择
fix: 保存失败时保留原草稿
docs: 更新构建说明
refactor: 调整导出接口的返回类型
```

- 新功能、修复、性能优化分别用 `feat`、`fix`、`perf`。
- 文档、代码格式、重构、测试分别用 `docs`、`style`、`refactor`、`test`。
- 构建、持续集成、日常维护、回退分别用 `build`、`ci`、`chore`、`revert`。

例如 `feat(editor): 支持表格多选`、`feat!: 调整接口`、`fix: 修复 UI 问题` 和 `docs: Update guide` 都会被拒绝。合并、回退等自动生成的标题也需要改为符合上述格式的中文提交信息。

## 检查

`pre-commit` 使用 `git diff --cached --check` 检查暂存差异，并用 rustfmt 检查暂存的 Rust 文件。`commit-msg` 检查提交信息首行及正文。两个钩子都不会修改工作区或自动暂存文件。

可用 `git hook run pre-commit` 单独检查暂存内容。若格式检查失败，运行 `cargo fmt --all` 后检查差异，再用 `git add -p` 选择要提交的修改。

根据 [AGENTS.md](AGENTS.md) 的约定，提交或推送前还需要单独运行以下工作区检查。

```powershell
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --no-fail-fast
```
