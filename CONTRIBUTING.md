# Contributing to AudioFlow / 参与贡献

感谢你关注并愿意参与 AudioFlow 的开发与硬件适配！  
Thank you for helping improve AudioFlow!

## 开发环境 / Development Setup

- **OS**: Windows 10 / 11 (x64)
- **Toolchain**: Rust stable (`x86_64-pc-windows-msvc`)

```powershell
# 运行严格静态检查与全工作区测试（提交 PR 前必须通过）
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 本地开发启动
cargo run -p audioflow-gpui
```

## 代码规范与约束 / Guidelines

1. **多语言同步**：`crates/audioflow-gpui/assets/locales/` 下的 8 个语言文件必须保持键集完全一致，所有代码中引用的 `t(lang, "...")` 键必须存在。`cargo test --workspace` 会自动校验。
2. **设备库与协议安全**：
   - 修改 `device-db/*.json` 或硬件驱动后，请务必跑通 `device_db::tests` 与对应驱动的编码/回环测试。
   - 任何涉及硬件写入的逻辑不得在未校验范围/有限性（`is_finite()`）的情况下下发到设备。
   - 保持 `audioflow.exe` 平时以非管理员权限运行。
3. **提交实机验证 / 新设备适配**：
   - 如无编程环境，也可以直接通过 **设置 → 诊断与兼容 → 复制诊断报告**，使用 [Issue 模板](https://github.com/wyr12353/AudioFlow/issues/new/choose) 提交实机测试结果或新设备抓包资料。

## 如何新增设备 / Adding a New Device

完整的设备库架构与字段规范见 [`docs/DEVICE_LIBRARY_IMPLEMENTATION_PLAN.md`](./docs/DEVICE_LIBRARY_IMPLEMENTATION_PLAN.md)（第 5 节「日常维护流程」）。  
See [`docs/DEVICE_LIBRARY_IMPLEMENTATION_PLAN.md`](./docs/DEVICE_LIBRARY_IMPLEMENTATION_PLAN.md) (section 5) for the catalog schema and maintenance rules.

1. 编辑 `device-db/` 下对应协议家族的 `.json` 文件，新增或更新型号记录，并填写准确的 `art_kind`、`match_rules` 与 `sources`。  
   Edit the matching family file under `device-db/`, then fill in accurate `art_kind`, `match_rules`, and `sources`.
2. 运行设备库单元测试与严格静态检查：  
   Run the device catalog tests and strict lint checks:
   ```powershell
   cargo test -p audioflow-core device_db
   cargo clippy --workspace --all-targets -- -D warnings
   ```
3. 刷新开发者参考设备表（`docs/AudioFlow_支持设备列表.xlsx`）：  
   Refresh the developer reference spreadsheet (`docs/AudioFlow_支持设备列表.xlsx`):
   ```powershell
   python scripts/export_device_table.py
   ```
4. 若新增了面向用户的支持机型，同步更新 [`SUPPORTED_DEVICES.md`](./SUPPORTED_DEVICES.md)。  
   If the new model is user-facing, also update [`SUPPORTED_DEVICES.md`](./SUPPORTED_DEVICES.md).

## 行为准则 / Code of Conduct

参与本项目即表示同意遵守 [CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md)。  
Participation in this project is governed by [CODE_OF_CONDUCT.md](./CODE_OF_CONDUCT.md).

## 提交 Pull Request / Opening a PR

- 请按 PR 模板填写改动背景、测试结果与受影响设备范围。
- 保持单次 PR 聚焦一个清晰主题，便于审查与生成变更日志。
- Fill in the PR template with the background, test results, and affected devices.
- Keep each PR focused on one clear topic so review and changelog notes stay readable.
