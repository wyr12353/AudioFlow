# vendor 目录说明与升级指南

本目录存放 AudioFlow 构建所必需的 **GPUI 本地补丁版**。工作区根 `Cargo.toml` 通过
`[patch.crates-io]` 把 `gpui` 与 `gpui_renderer_d3d11` 指向这里，因此**这些源码必须随仓库一起提交**，
否则克隆或 CI 无法构建。

## 基线版本

- `gpui`：`0.3.0`（crates.io 发布版）
- `gpui_renderer_d3d11`：`0.3.0`（crates.io 发布版）

## 补丁内容：GPU 实时背景模糊

上游 GPUI 没有"采样当前渲染目标并模糊"的绘图原语，AudioFlow 的弹层/模态此前只能截屏后
在 CPU 做高斯模糊。本补丁新增了完整的 backdrop blur 管线：

| 文件 | 改动 |
| --- | --- |
| `gpui/src/scene.rs` | 新增 `BackdropBlur` 原语；场景把模糊视为 **draw order 屏障**（`has_backdrop_blur`），保证其只采样"先于它绘制"的内容，并单独批量提交；`PaintedPath` 支持 `paint_path_at` 平移复用已缓存的 `PathTiles`。 |
| `gpui/src/path_builder.rs` + `path_winding.rs` | `Path` 按 `scale_factor` 缓存 bin 后的 `PathTiles`（共享 `Arc`），静态矢量形状不再每帧重新分块。 |
| `gpui/src/window.rs` | 新增 `Window::paint_backdrop_blur(bounds, corner_radii, blur_radius, tint, saturation, opacity)`（圆角半径按 bounds 尺寸裁剪，避免 `999px` 胶囊圆角导致 SDF 丢弃整个模糊区域）、`paint_concave_corner_fillet(bounds, radius, fill)`（工作区左上角内圆角直接替换，兼容 Mica/Acrylic 透明混合与滚动裁切）、`paint_path_at` 以及不清脏视图的 `request_animation_frame_clean`。 |
| `gpui_renderer_d3d11/build.rs` | 注册 `backdrop_blur` 着色器模块。 |
| `gpui_renderer_d3d11/src/directx_renderer.rs` | `CopySubresourceRegion` 抓取渲染目标局部；5-pass mip 降采样/升采样模糊（3 次下行 + 2 次上行），处理圆角、饱和度和不透明着色；负 `blur_radius` 跳过模糊直通合成用于内圆角过渡；不透明 quad 在首个模糊 order 处分批；模糊合成按覆盖度与模糊前像素插值，支持圆角抗锯齿与元素淡入淡出；模糊纹理占用 `t4/t5`，避免覆盖路径着色器使用的 `t2/t3`。 |
| `gpui_renderer_d3d11/src/shaders.hlsl` | 新增 `backdrop_blur_vertex` / `backdrop_blur_fragment`；`backdrop_composite_fragment` 与模糊前像素按 `coverage` 线性混合，完全覆盖的内部像素走免采样快路径，负 `blur_step` 时执行左上角四分之一圆抗锯齿内圆角替换。 |

业务侧唯一调用点是 `crates/audioflow-gpui/src/views/widgets.rs` 的 `frosted_surface_box`，
弹层、模态、Toast 与下拉菜单均通过它获得实时玻璃效果。

## 构建约定

- 这两个包被 `[workspace] exclude` 排除，不会参与工作区的 `cargo fmt` / `cargo clippy --workspace`。
- 忽略各自目录下的 `target/` 与 `Cargo.lock`（见根 `.gitignore`）。
- 仅 D3D11 渲染器实现了模糊原语；AudioFlow 目前只面向 Windows，若未来引入其他后端需要同步实现。

## 升级步骤

1. 下载新的 crates.io 源码包，解压覆盖 `vendor/gpui`（保留本文件），并清理构建不需要的冗余文件以控制仓库体积：删除 `.cargo-ok`、`docs/`、`test_fonts/`、`tests/`，以及 `examples/` 中除 `examples/image/exif-orientation-rotate-180.jpg`（`src/platform.rs` 单测 `include_bytes!` 引用）外的全部示例与媒体资源，同时移除 `vendor/gpui/Cargo.toml` 中的 `[[example]]` 与 `[[test]]` 声明块。
2. 按上表重新移植 `scene.rs`、`window.rs` 的改动；渲染器侧移植 `build.rs`、`renderer`、`shaders.hlsl`。
3. 同步更新两个 `Cargo.toml` 的 `version` 与根 `Cargo.lock`（`cargo update -p gpui` 后确认 patch 生效）。
4. 运行 `cargo check -p audioflow-gpui`，并实机确认弹层模糊、HUD、Toast 与圆角裁切正常。
5. 在提交信息中注明基线版本与移植差异，便于回溯。
