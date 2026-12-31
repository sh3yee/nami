# Lume 原生 Markdown 渲染与编辑库

`lume-markdown-renderer` 是 Lume 纯 Rust 引擎的统一对外门面，负责在桌面宿主的原生 CPU 画布上排版、绘制与所见即所得编辑 Markdown。明暗样式沿用 Lume 的正文颜色和排版设置，涵盖标题层级、引用、任务框、圆角表格、代码语言栏、语法着色、公式与 Mermaid。

## Windows 原生编辑示例

```powershell
cargo run --release --example viewer
cargo run --release --example viewer -- "C:\path\to\document.md"
```

无路径时打开可编辑样例，`Ctrl+T` 可新建空白文档。支持 `Ctrl+O` 打开文件或拖入 UTF-8 Markdown。`Ctrl+S` 保存，`Ctrl+Shift+S` 另存为。保存直接写入原文，保留原有 UTF-8 BOM 和未修改内容的行尾。关闭或换文档前会询问如何处理未保存内容。

- 支持中文输入法、鼠标拖选、双击选词、三击选段、Shift 扩选、`Ctrl+Z` 撤销，以及 `Ctrl+Y` 或 `Ctrl+Shift+Z` 重做。
- 支持富文本与智能粘贴：`Ctrl+V` 自动将剪贴板 HTML 语义转换为 Markdown，选中文本粘贴网址生成链接、粘贴图片网址生成图片、粘贴 TSV 转为 GFM 表格、粘贴剪贴板截图自动保存并插入图片；`Ctrl+Shift+V` 以转义后的纯文本粘贴；向窗口拖入图片文件直接插入图片引用。
- 支持文档内查找与替换：`Ctrl+F` 查找、`Ctrl+H` 替换、`F3` / `Shift+F3` 跳转上下匹配，支持区分大小写（`Aa`）、全词匹配（`W`）、实时高亮装饰与单步撤销的「全部替换」。
- 支持富文本与源码视图无损切换：按 `Ctrl+/`（或 `Ctrl+Shift+M` / 点击右下角模式胶囊）在所见即所得与带行号、语法高亮的 Markdown 源码视图之间切换，共享同一份 `Rope` 原文、选区与撤销栈。
- 支持对象级原位编辑：单击图片显示选中框、拖拽缩放手柄与浮动操作条（50%/75%/100%/原图、左/中/右对齐、双击或点「编辑」修改 alt/路径/标题、Delete 删除）；`Ctrl+K` 或右键编辑链接地址与标题（悬停左下角显示网址预览）；悬停代码块显示语言切换与一键复制；点击 Callout 徽标快速切换提示类型或转为普通引用；点击/右键公式、脚注与 HTML 块直接进入原位源码编辑。
- 选中文字可用浮动格式工具栏，也可以右击打开菜单。`Ctrl+B` 加粗，`Ctrl+I` 斜体，`Ctrl+E` 行内代码，`Ctrl+Alt+X` 删除线。`Ctrl+Alt+0` 至 `6` 切换正文和标题，`Ctrl+Alt+7` / `8` 切换有序和无序列表，`Ctrl+Shift+B` 转为引用。
- 点击任务框可直接切换状态。在表格中按 `Tab` / `Shift+Tab` 切换单元格，按 `Enter` 退出表格并在下方新起段落，按 `Shift+Enter` 在单元格内插入 `<br>`；跨单元格拖选或 `Shift+单击` 后按 `Backspace` / `Delete` 会清空选中单元格并保留表格结构，右键菜单支持批量增删行列与全套列对齐。`Ctrl+单击` 目录、脚注或链接可跳转。
- 排版涵盖 CommonMark、GFM 表格和任务列表、行内与块级公式、脚注、`[toc]`、YAML 文档属性与 GitHub 提示块。LaTeX 和 Mermaid 使用原生渲染支持的语法，无法解析的 Mermaid 保留代码块。
- 示例异步加载本地 PNG、JPEG、GIF 首帧、WebP、BMP、ICO 和 SVG，支持相对路径、`typora-root-url` 和内嵌图片。资源缺失或超出示例的解码限额时显示替代文字。远程图像可由宿主加载后通过 `set_image` 提交像素。
- HTML 支持静态块和行内样式。HTML 内嵌网页、音频和视频显示来源链接，网页链接由系统浏览器打开。

## 宿主接入

```rust
use lume_markdown_renderer::{Frame, MarkdownRenderer, Rect};

fn paint_document(
    markdown: &mut MarkdownRenderer,
    frame: &mut Frame<'_>,
    viewport: Rect,
    scroll_y: f32,
) -> f32 {
    markdown.paint(frame, viewport, scroll_y).scroll_y
}
```

- 用 `MarkdownRenderer::new` 或 `set_markdown` 传入 Markdown。用 `MarkdownStyle::lume_light` 或 `lume_dark` 选择画布主题。换字体或字体度量变化后调用 `invalidate_fonts`。
- 可通过 `image_destinations` 取得正文里的图片地址，再用 `set_image` 提供 RGBA 像素。跨文档复用渲染器时，调用 `clear_images` 清除旧文档图片。
- `layout` 返回文档尺寸，`paint` 绘制可见区域并返回实际滚动位置，`source_at` 返回上一帧坐标对应的 UTF-8 字节偏移（含原有 BOM），`link_at` 和 `anchor_scroll` 用于实现链接与锚点导航。
- 编辑宿主可使用 `MarkdownEditor` 接收原生输入、维护选区与撤销历史、绘制正文与选区，并通过 `caret_rect` 获取输入法候选窗位置；`write_markdown` 会将 UTF-8 原文直接写入宿主提供的写入器。
