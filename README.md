# 耳机外放 / Headphone Booster

将系统声音经过增益与前瞻限幅后从耳机播放，使耳机在未佩戴时也能当作桌面外放使用。

Routes system audio through headphones with gain and look-ahead limiting, so they can serve as desk speakers when you are not wearing them.

[简体中文](#简体中文) · [English](#english)

## 工作原理 / How it works

运行期间，应用把系统默认输出切换到虚拟声卡，其他应用的声音因此进入虚拟声卡的采集端；音频引擎从采集端取流，依次进行可选单声道混合、0–30 dB 增益、4 ms 前瞻限幅与漂移校正重采样，再送往所选的物理输出设备。停止外放或正常退出时，系统默认输出恢复为启动前的设备；异常退出时留下的路由状态会在下次启动时恢复。

While running, the app switches the system default output to a virtual sound card, so audio from other applications arrives at the card's capture side. The engine reads that stream, applies optional mono mixing, 0–30 dB gain, 4 ms look-ahead limiting, and drift-corrected resampling, then plays the result on the selected physical output device. Stopping or quitting restores the previous default output. If the app exits unexpectedly, the saved routing state is restored on the next launch.

```mermaid
flowchart LR
    A["系统其他应用<br/>Other applications"] --> B["虚拟声卡<br/>VB-Cable / BlackHole 2ch<br/>/ null sink"]
    B --> C["采集<br/>Capture"]
    C --> D["可选单声道<br/>Optional mono"]
    D --> E["增益<br/>Gain 0–30 dB"]
    E --> F["前瞻限幅<br/>Look-ahead limiter"]
    F --> G["漂移校正重采样<br/>Drift-corrected resampling"]
    G --> H["物理输出设备<br/>Physical output"]
```

### 平台与依赖 / Platforms and dependencies

| 平台 / Platform | 系统要求 / Requirements | 虚拟声卡与路由 / Virtual device and routing | 额外依赖 / Extra dependency |
| --- | --- | --- | --- |
| Windows | 10 及以上 / 10 or later | [VB-Cable](https://vb-audio.com/Cable/)：系统默认输出切换到 `CABLE Input`，从 `CABLE Output` 采集 / default output switched to `CABLE Input`, captured from `CABLE Output` | VB-Cable |
| macOS | 11 及以上 / 11 or later | BlackHole 2ch：系统默认输出切换到 BlackHole / default output switched to BlackHole | BlackHole 2ch（`brew install blackhole-2ch`） |
| Linux | PulseAudio 或 PipeWire，并启用 `pipewire-pulse` / PulseAudio or PipeWire with `pipewire-pulse` | 运行期间创建并切换到 `headphone-booster-sink` 空接收器 / creates and switches to the `headphone-booster-sink` null sink while running | `pactl`、`libpulse` / `pactl`, `libpulse` |

## 简体中文

### 功能

- **增益**：0–30 dB 连续调节，修改后立即生效。
- **前瞻限幅**：4 ms 前瞻，天花板为 −0.3 dBFS，恢复时间为 120 ms，可独立开关。
- **单声道混合**：将左右声道合并后同时送往两侧。
- **实时电平**：显示左右声道峰值与限幅衰减量。
- **输出设备选择**：可选择物理输出设备，默认跟随系统默认输出。
- **托盘常驻**：关闭窗口后窗口隐藏，音频处理继续进行。
- **托盘菜单**：提供「显示窗口」「开始外放」「停止外放」「开机自启」「退出」。
- **开机自启**：登录系统后以 `--autostart` 参数在后台启动并自动开始外放；启动失败时显示窗口。
- **单实例**：重复启动只显示已有窗口，不会启动第二套音频处理。
- **设置持久化**：增益、限幅器、单声道与输出设备保存到 `preferences.json`。
- **路由恢复**：停止或退出时恢复系统默认输出；异常退出后，下次启动时恢复。
- **日志**：写入应用数据目录的 `logs/`。

### 安装与使用

#### 1. 安装虚拟声卡

**Windows**：从 [VB-Cable 官方页面](https://vb-audio.com/Cable/) 下载并安装 VB-Cable，按安装程序提示完成安装。安装后系统中会出现 `CABLE Input`（播放端）与 `CABLE Output`（采集端）。应用不内置驱动安装包：驱动再分发受许可限制，安装也需要管理员权限。未检测到 VB-Cable 时，点击「开始外放」会显示下载地址。

**macOS**：安装 BlackHole 2ch：

```bash
brew install blackhole-2ch
```

也可以从 [BlackHole 官方页面](https://existential.audio/blackhole/) 下载安装。

**Linux**：安装 PulseAudio 或 PipeWire 的 PulseAudio 兼容层，并确保 `pactl` 与 `libpulse` 可用。使用 PipeWire 时需要启用 `pipewire-pulse`。可以用以下命令检查连接：

```bash
pactl info
```

应用会在运行期间创建名为 `headphone-booster-sink` 的空接收器，并将系统默认输出切换到它。

#### 2. 将输出音量调到最大

开始前，把系统输出音量与耳机或有源音箱自身的音量调到最大。应用不修改端点音量；物理输出端点的音量过低会抵消处理链中加入的增益。

#### 3. 开始与停止外放

1. 启动应用。
2. 在「输出设备」中选择耳机或有源音箱。默认选项为「跟随系统默认输出」；设备列表发生变化后，点击「刷新」。
3. 点击「开始外放」。应用将系统默认输出切换到虚拟声卡，其他应用的声音进入处理链。
4. 调整「增益」，并观察左右声道电平与「限幅 −x.x dB」衰减读数。
5. 点击「停止外放」，系统默认输出恢复为开始前的设备。

#### 4. 托盘与后台运行

- 关闭窗口只隐藏窗口，应用继续在后台处理音频。
- 单击托盘图标可以显示或隐藏窗口。
- 托盘菜单提供「显示窗口」「开始外放」「停止外放」「开机自启」「退出」。
- 「退出」会停止音频引擎并恢复系统默认输出。

#### 5. 开机自启

在「后台」面板或托盘菜单中开启「开机自启」。登录系统后，应用以 `--autostart` 参数在后台启动，窗口保持隐藏，并按已保存的设置自动开始外放；如果启动失败，窗口会显示。自启项指向当前可执行文件；移动应用后需要重新开启开机自启。

#### 6. 单实例

应用只运行一个实例。再次启动时，已有实例会显示主窗口，不会启动第二套音频处理。

#### 7. 设置持久化

增益、限幅器、单声道与输出设备保存在应用数据目录的 `preferences.json` 中。默认值为 12 dB 增益、限幅器开启、单声道关闭、输出跟随系统默认。

应用数据目录：

| 平台 | 目录 |
| --- | --- |
| Windows | `%APPDATA%\com.lo.headphonebooster` |
| macOS | `~/Library/Application Support/com.lo.headphonebooster` |
| Linux | `$XDG_DATA_HOME/com.lo.headphonebooster`（通常为 `~/.local/share/com.lo.headphonebooster`） |

目录中还包含 `logs/` 日志，以及运行期间记录路由、用于异常退出恢复的 `route-state.json`。

### 下载与安装

#### Windows（推荐）

从 [GitHub Releases](https://github.com/hongweifei/headphone-booster/releases) 下载 Windows 安装包（NSIS `.exe`）。

安装器按当前用户安装，不需要管理员权限；安装时可以选择安装目录，完成后会创建开始菜单快捷方式、注册卸载入口，并可以直接启动应用。

第一次使用前仍需按上文「安装虚拟声卡」安装 VB-Cable；应用不内置驱动。

发布包未做代码签名，Windows SmartScreen 可能提示「Windows 已保护你的电脑」。点击「更多信息」→「仍要运行」即可继续。正式分发建议使用代码签名证书，以消除该提示。

卸载：打开 Windows「设置」→「应用」→「已安装的应用」，找到「耳机外放」并选择「卸载」。卸载器会移除开机自启项，但保留 `preferences.json` 与日志；需要彻底清理时，手动删除上文列出的应用数据目录。

#### macOS

从 Releases 下载 `.dmg`，打开后将应用拖入「应用程序」。

发布包未签名、未公证时，Gatekeeper 会阻止首次打开。可以在「访达」中按住 Control 点击应用图标并选择「打开」，或在系统「设置」→「隐私与安全性」中点击「仍要打开」。

使用前需要安装 BlackHole 2ch，方法见上文「安装虚拟声卡」。

卸载：退出应用，将应用从「应用程序」移到废纸篓；按需删除应用数据目录与 BlackHole 2ch。

#### Linux

从 Releases 下载 AppImage、`.deb` 或 `.rpm` 包，具体文件名以 Releases 页面为准。

```bash
# AppImage
chmod +x ./headphone-booster-*.AppImage
./headphone-booster-*.AppImage

# Debian / Ubuntu
sudo apt install ./headphone-booster-*.deb

# Fedora
sudo dnf install ./headphone-booster-*.rpm
```

运行需要 PulseAudio 或 PipeWire（启用 `pipewire-pulse`），以及 `pactl` 与 `libpulse`。

卸载：使用包管理器移除已安装的包（例如 `sudo apt remove headphone-booster` 或 `sudo dnf remove headphone-booster`）；AppImage 直接删除文件即可。按需删除应用数据目录。

#### 升级

下载新版本并覆盖安装即可。`preferences.json` 会保留；如果安装路径发生变化，需要在应用「后台」面板重新开启开机自启。

#### 版本与发布

当前版本为 0.1.0。所有发布包由 GitHub Actions 在推送 `v*` 标签时构建为 draft release，维护者审核后发布。Windows 版本在本地构建并验证；macOS 与 Linux 版本由 CI 构建，首次发布时验证。

### 从源码构建

需要的环境：

- Rust 1.85 及以上。
- Node.js 20.19 及以上，或 22.12 及以上。
- 各平台 Tauri 2 所需的系统依赖，参见 [Tauri 2 前置条件](https://v2.tauri.app/start/prerequisites/)。
- Windows 需要 WebView2；Windows 10 与 11 通常已预装。
- Linux 额外安装 `libpulse-dev`、`pkg-config`、`libwebkit2gtk-4.1-dev` 与 `build-essential`。

构建命令：

```bash
npm install
npm run tauri dev
npm run tauri build
```

`npm install` 安装前端依赖；`npm run tauri dev` 启动开发模式；`npm run tauri build` 构建发布版本。构建产物位于 Cargo 工作区的 `target/` 目录。Windows 下可执行文件为 `target/release/headphone-booster.exe`，安装包位于 `target/release/bundle/`。

### 项目结构

```text
.
├── src/                  前端界面（Vite + TypeScript）
├── src-tauri/            Tauri 桌面外壳
├── crates/audio-engine/  音频引擎
├── index.html
├── package.json
└── Cargo.toml            Cargo 工作区清单
```

### 注意事项与物理限制

- 处理链会引入约 100–200 ms 的延迟。
- 开启限幅时，数字峰值被限制在 −0.3 dBFS。对已经达到满刻度的内容，12 dB 与 30 dB 不会让峰值更大，只会提高较安静部分的响度。
- 软件不能超过耳机放大器与耳机单元的物理输出能力。若需要房间级音量，请使用耳机放大器或有源音箱。
- 单声道模式对左右声道不相关的立体声内容会造成约 3 dB 的电平损失。
- 运行期间系统默认输出会切换到虚拟声卡；停止外放或正常退出时恢复。异常退出后，下次启动会恢复之前保存的路由。Windows 会恢复控制台、多媒体与通信三个音频角色的默认输出。
- 不要将输出设备选为虚拟声卡本身（VB-Cable、BlackHole 2ch 或 `headphone-booster-sink`），否则会形成音频回路。
- 限幅器只防止数字削波，不能替代听力保护，也不能防止耳机单元过载。

### 许可证

本项目使用 MIT 许可证，详见 [LICENSE](LICENSE)。

## English

### Features

- **Gain**: continuous 0–30 dB adjustment, applied immediately.
- **Look-ahead limiter**: 4 ms look-ahead, −0.3 dBFS ceiling, 120 ms release; can be switched off.
- **Mono mix**: combines the left and right channels and sends the result to both sides.
- **Live meters**: left/right peak levels and limiter gain reduction.
- **Output selection**: choose a physical output device, or follow the system default.
- **Tray-resident operation**: closing the window hides it while audio processing continues.
- **Tray menu**: show window, start, stop, start at login, and quit.
- **Start at login**: launches hidden with `--autostart` and begins playback from the saved settings; if playback cannot start, the window is shown.
- **Single instance**: launching the app again focuses the existing window instead of starting a second audio pipeline.
- **Persistent settings**: gain, limiter, mono, and output device are stored in `preferences.json`.
- **Routing recovery**: the system default output is restored on stop or quit, and after an unexpected exit on the next launch.
- **Logs**: written to `logs/` in the application data directory.

### Installation and usage

The application interface is currently in Chinese; UI labels are quoted in Chinese with an English gloss.

#### 1. Install a virtual audio device

**Windows**: download and install VB-Cable from the [official page](https://vb-audio.com/Cable/), following the installer's prompts. The app uses `CABLE Input` as the playback endpoint and captures from `CABLE Output`. The driver is not bundled: redistribution is restricted by its license, and installation requires administrator rights. If VB-Cable is missing, clicking 开始外放 (Start) shows a download link.

**macOS**: install BlackHole 2ch:

```bash
brew install blackhole-2ch
```

It can also be installed from the [BlackHole website](https://existential.audio/blackhole/).

**Linux**: install PulseAudio or PipeWire with its PulseAudio compatibility layer, and make sure `pactl` and `libpulse` are available. With PipeWire, enable `pipewire-pulse`. Check the connection with:

```bash
pactl info
```

While running, the app creates a null sink named `headphone-booster-sink` and switches the system default output to it.

#### 2. Set the output volume to maximum

Before starting, set the system output volume and the volume control on the headphones or powered speakers to maximum. The app does not change endpoint volume; a low physical output level will cancel out the gain added by the processing chain.

#### 3. Start and stop

1. Launch the app.
2. Choose the headphones or powered speakers under 输出设备 (Output device). The default is 跟随系统默认输出 (Follow system default); click 刷新 (Refresh) after connecting or removing a device.
3. Click 开始外放 (Start). The app switches the system default output to the virtual device, and audio from other applications enters the processing chain.
4. Adjust 增益 (Gain) and watch the left/right level meters and the 限幅 (Limiter) reduction readout.
5. Click 停止外放 (Stop). The system default output returns to the device that was active before starting.

#### 4. Tray and background operation

- Closing the window hides it; audio processing continues in the background.
- Clicking the tray icon shows or hides the window.
- The tray menu provides 显示窗口 (Show window), 开始外放 (Start), 停止外放 (Stop), 开机自启 (Start at login), and 退出 (Quit).
- 退出 (Quit) stops the audio engine and restores the system default output.

#### 5. Start at login

Turn on 开机自启 (Start at login) in the 后台 (Background) panel or from the tray menu. At login, the app starts hidden with the `--autostart` argument and begins playback using the saved settings. If playback cannot start, the window is shown. The login item points to the current executable, so re-enable it after moving the app.

#### 6. Single instance

Only one instance runs. Launching the app again brings the existing window to the front instead of starting a second audio pipeline.

#### 7. Saved settings

Gain, limiter, mono, and output device are stored in `preferences.json` in the application data directory. Defaults are 12 dB gain, limiter on, mono off, and output following the system default.

| Platform | Directory |
| --- | --- |
| Windows | `%APPDATA%\com.lo.headphonebooster` |
| macOS | `~/Library/Application Support/com.lo.headphonebooster` |
| Linux | `$XDG_DATA_HOME/com.lo.headphonebooster` (usually `~/.local/share/com.lo.headphonebooster`) |

The directory also contains `logs/` and `route-state.json`, which records routing during a run so it can be restored after an unexpected exit.

### Download and installation

#### Windows (recommended)

Download the Windows installer (NSIS `.exe`) from [GitHub Releases](https://github.com/hongweifei/headphone-booster/releases).

The installer installs for the current user and does not require administrator rights. It lets you choose the installation directory, creates a Start menu shortcut, registers an uninstall entry, and offers to launch the app when finished.

VB-Cable is still required for first use; see Install a virtual audio device above. The driver is not bundled.

The packages are not code-signed, so Windows SmartScreen may warn that Windows protected your PC. Click More info → Run anyway to continue. A code signing certificate is recommended for official distribution.

To uninstall, open Settings → Apps → Installed apps, select Headphone Booster, and choose Uninstall. The uninstaller removes the start-at-login entry but keeps `preferences.json` and the logs. To remove everything, delete the application data directory listed above.

#### macOS

Download the `.dmg` from Releases, open it, and drag the app into Applications.

Without signing or notarization, Gatekeeper blocks the first launch. Control-click the app in Finder and choose Open, or allow it under System Settings → Privacy & Security → Open Anyway.

BlackHole 2ch is required; see Install a virtual audio device above.

To uninstall, quit the app and move it from Applications to the Trash. Delete the application data directory and BlackHole 2ch if they are no longer needed.

#### Linux

Download the AppImage, `.deb`, or `.rpm` package from Releases. Use the file names shown on the Releases page.

```bash
# AppImage
chmod +x ./headphone-booster-*.AppImage
./headphone-booster-*.AppImage

# Debian / Ubuntu
sudo apt install ./headphone-booster-*.deb

# Fedora
sudo dnf install ./headphone-booster-*.rpm
```

Running requires PulseAudio or PipeWire with `pipewire-pulse`, plus `pactl` and `libpulse`.

To uninstall, remove the installed package with your package manager (for example `sudo apt remove headphone-booster` or `sudo dnf remove headphone-booster`), or delete the AppImage. Delete the application data directory if needed.

#### Upgrading

Download a newer version and install it over the existing one. `preferences.json` is preserved. If the installation path changes, re-enable start at login in the Background panel.

#### Version and releases

The current version is 0.1.0. All packages are built by GitHub Actions when a `v*` tag is pushed and uploaded as a draft release, which a maintainer reviews and publishes. The Windows build is verified locally; the macOS and Linux builds are produced by CI and are verified at the first release.

### Building from source

Requirements:

- Rust 1.85 or later.
- Node.js 20.19 or later, or 22.12 or later.
- The system dependencies required by Tauri 2 for your platform; see [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/).
- Windows: WebView2, usually preinstalled on Windows 10 and 11.
- Linux: `libpulse-dev`, `pkg-config`, `libwebkit2gtk-4.1-dev`, and `build-essential`.

Build commands:

```bash
npm install
npm run tauri dev
npm run tauri build
```

`npm install` installs frontend dependencies; `npm run tauri dev` runs the development build; `npm run tauri build` produces a release build. Build output goes to the workspace `target/` directory. On Windows the executable is `target/release/headphone-booster.exe`, and installers are under `target/release/bundle/`.

### Project layout

```text
.
├── src/                  Frontend (Vite + TypeScript)
├── src-tauri/            Tauri desktop shell
├── crates/audio-engine/  Audio engine
├── index.html
├── package.json
└── Cargo.toml            Cargo workspace manifest
```

### Notes and physical limits

- The processing chain adds about 100–200 ms of latency.
- With the limiter on, digital peaks are held at −0.3 dBFS. For material already at full scale, 12 dB and 30 dB produce the same peak level; the extra gain raises quieter passages instead.
- Software cannot exceed the physical output of the headphone amplifier and drivers. Room-level volume requires a headphone amplifier or powered speakers.
- Mono mode costs about 3 dB on uncorrelated stereo material.
- The system default output changes while the app runs and is restored on stop or quit. After an unexpected exit, the saved routing is restored on the next launch. On Windows this covers the Console, Multimedia, and Communications roles.
- Do not select the virtual device itself (VB-Cable, BlackHole 2ch, or `headphone-booster-sink`) as the output; that creates a feedback loop.
- The limiter prevents digital clipping. It does not protect your hearing or prevent driver overload.

### License

This project is released under the MIT License. See [LICENSE](LICENSE).