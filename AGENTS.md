# Cervine Kitchen 工程规范

## 架构概览
Cervine Kitchen 是使用 Rust 与现代 TypeScript 前端完全重写的 Android / HyperOS ROM 解包、打包、转换与工程化工作台（重构上游 MIO-KITCHEN-SOURCE，视觉体系对齐 Cervine Settings 与 Cervine Link）。

## 工程红线
1. 后端核心格式解析与打包逻辑全部在 `crates/` 下以类型安全、零 `chdir` 全局状态、支持并发取消的 Rust 实现，严禁 `unwrap()` 暴露给不可信文件输入，所有解析器须校验偏移边界与整数溢出。
2. 禁止写入 `.ps1` 文件；文本文件统一 UTF-8 无 BOM 与 LF 换行。
3. 前端位于 `frontend/`，零运行时第三方依赖（仅 TypeScript + Vite 构建工具），遵循 Cervine 视觉规范：
   - 严禁 Emoji 与装饰性 Unicode 符号（禁用 `→`、`←`、`•`、`·`、`✓`、`✗`、`—` 等），全部使用内联 SVG 矢量图标。
   - 严禁 `innerHTML` / `outerHTML` / `insertAdjacentHTML` / `document.write`。
   - 保留 Cervine 鹿标矢量图标、8 套莫奈色板、浅深模式、3 种玻璃材质（`acrylic` / `mica` / `crystal`）、原生 `<dialog>` 破坏性操作二次确认、原生 `popover` 浮层与底部常驻 `TERMINAL` 实时日志抽屉。
4. 改动 Rust 代码后必须运行 `cargo test --workspace`；改动前端后必须运行 `npm run build` 与 `npm test`。
