# Security Policy / 安全策略

## 安全设计原则 / Security Model

AudioFlow 在设计上遵循最小权限与可验证性原则：

1. **非管理员日常运行**：主程序 `audioflow.exe` 始终以标准用户权限运行，不申请全局管理员权限。
2. **受控的内置驱动提权助手**：内置的微软 WHQL 签名 `libusb-win32 v1.4.0.2` 过滤驱动仅在用户主动点击「安装 / 卸载」时通过单次 UAC 子进程执行，且前后两端均严格校验硬编码的解码耳放 `VID:PID` 白名单，绝不向键盘、鼠标、存储或任意其他 USB 设备挂载过滤驱动；结果文件仅允许写入规范化后的临时目录并采用 `create_new` 防止覆盖已有文件。
3. **更新包完整性校验**：内置自动更新器通过 Windows CNG SHA-256 强制校验官方 Release 中的 `SHA256SUMS.txt` 后才启动安装程序。
4. **隐私保护**：所有设置、预设与缓存仅保存在本地 `%APPDATA%\AudioFlow`，无任何遥测上报；复制诊断报告时自动脱敏设备序列号、HID 路径、端点 GUID 与用户路径。

## 报告安全漏洞 / Reporting a Vulnerability

如果你发现了安全隐患（例如提权助手边界问题、更新校验绕过或本地文件写入漏洞），请**不要**直接在公开 Issue 中披露利用细节，请通过 GitHub Security Advisories（仓库 **Security → Report a vulnerability**）私密联系维护者。我们会在确认后尽快修复并致谢。
