# Security Policy / 安全策略

## 安全设计原则 / Security Model

AudioFlow 在设计上遵循最小权限与可验证性原则：

1. **非管理员日常运行**：主程序 `audioflow.exe` 始终以标准用户权限运行，并采用 per-user 安装（`%LOCALAPPDATA%\AudioFlow`）；安装、更新与日常运行都不申请管理员权限，只有启用/卸载软 EQ 或安装内置驱动时按需触发一次 UAC。
2. **受控的内置驱动提权助手**：内置的微软 WHQL 签名 `libusb-win32 v1.4.0.2` 过滤驱动仅在用户主动点击「安装 / 卸载」时通过单次 UAC 子进程执行。调用端与提权端都会校验硬编码的已验证解码耳放允许名单，再按当前播放端点的 USB ContainerId 与设备实例精确挂载，绝不向键盘、鼠标、存储或任意其他 USB 设备挂载过滤驱动。提权文件暂存在受 System32 ACL 保护的临时目录，并以 `create_new` 防止覆盖已有文件。
3. **更新包完整性校验**：内置自动更新器通过 Windows CNG SHA-256 强制校验官方 Release 中的 `SHA256SUMS.txt` 后才启动安装程序。
4. **隐私保护**：所有设置、预设与缓存仅保存在本地 `%APPDATA%\AudioFlow`，无任何遥测上报；复制诊断报告时自动脱敏设备序列号、HID 路径、端点 GUID 与用户路径。
5. **原生自研 APO（AudioFlow DSP）**：构建时将 APO DLL 与端点管理脚本的 SHA-256 摘要内嵌到主程序；安装或修复时仅在二次哈希校验通过后将 DLL 复制到仅管理员可写的 `%ProgramData%\AudioFlow\APO` 受保护目录并注册受保护副本。快照目录 `%PUBLIC%\Documents\AudioFlow\Apo\snapshots` 设置显式加固 ACL（当前用户 / `SYSTEM` / `Administrators` 完全控制，`LOCAL SERVICE` 只读）。APO 当前尚未通过 WHQL 签名，首次为当前输出设备启用需一次管理员授权；在受保护音频环境中可能启用可回滚的 `DisableProtectedAudioDG` 兼容开关，并在还原设备或卸载时恢复原始值。引擎 DLL 以版本化文件名安装，应用更新不会覆盖正在使用的组件。

## 报告安全漏洞 / Reporting a Vulnerability

如果你发现了安全隐患（例如提权助手边界问题、更新校验绕过或本地文件写入漏洞），请**不要**直接在公开 Issue 中披露利用细节，请通过 GitHub Security Advisories（仓库 **Security → Report a vulnerability**）私密联系维护者。我们会在确认后尽快修复并致谢。
