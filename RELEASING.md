# 发布流程 / Release process

面向维护者的发布步骤。发布前确认工作区干净，所有面向用户的改动已经合并到 `main`。

## 1. 同步版本号

以下文件中的版本号需要保持一致：

- `package.json`
- `src-tauri/tauri.conf.json`
- `src-tauri/Cargo.toml`
- `crates/audio-engine/Cargo.toml`

更新后运行 `cargo check`，让 `Cargo.lock` 中的版本号同步。

## 2. 更新变更日志

在 `CHANGELOG.md` 顶部新增版本小节，记录用户可见的变化并填写日期。提交版本号与变更日志：

```bash
git add package.json src-tauri/tauri.conf.json src-tauri/Cargo.toml crates/audio-engine/Cargo.toml Cargo.lock CHANGELOG.md
git commit -m "Release vX.Y.Z"
git push origin main
```

## 3. 打标签并推送

```bash
git tag vX.Y.Z
git push origin vX.Y.Z
```

推送 `v*` 标签会触发 `.github/workflows/` 中的 Release 工作流，在三个平台构建安装包并创建 draft release。需要重新构建时，在 GitHub Actions 中手动重新运行该工作流；已经发布的标签不要移动。

## 4. 审核并发布

- 检查 draft release 是否包含 Windows、macOS 与 Linux 资产，文件大小与版本号正确。
- Windows 安装包为 NSIS `.exe`，macOS 为 `.dmg`，Linux 为 AppImage、`.deb` 与 `.rpm`。
- 将 `CHANGELOG.md` 中的对应内容整理为发布说明，并写明系统要求与首次使用需要安装的虚拟声卡。
- 确认无误后发布 draft release。

## 5. 发布后检查

从 Releases 下载各平台资产，确认安装、启动、开始与停止外放、卸载流程正常，并核对卸载后 `preferences.json` 与日志是否按预期保留。发现问题时提升版本号并重新发布。

## 代码签名与公证（可选）

- Windows：未签名的安装包会触发 SmartScreen 提示；正式分发建议配置代码签名证书，在 Tauri 打包配置中启用签名，并通过 CI 密钥注入证书与密码。
- macOS：未签名或未公证时 Gatekeeper 会阻止首次打开；正式分发建议使用 Apple Developer ID 签名并提交公证，同样通过 CI 配置证书与凭据。
- 没有证书时，在发布说明中写明用户操作：Windows 点击「更多信息」→「仍要运行」；macOS 按住 Control 点击应用并选择「打开」，或在「隐私与安全性」中允许。