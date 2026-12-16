# Lapsit

[![license](https://img.shields.io/badge/license-GPL--3.0-green)](LICENSE)
[![tauri](https://img.shields.io/badge/tauri-2-blue)](https://tauri.app/)
[![release](https://img.shields.io/github/v/release/igous36/Lapsit?label=release&color=orange)](../../releases)
[![platform](https://img.shields.io/badge/platform-Windows-lightgrey)](#下载与安装)

> 轻量化画布延时录制应用，Artikit的录制模块。

Lapsit 是一款兼容Photoshop（24.2 或更新）、SAI 1/2（部分兼容版本）、Krita（5.0 或更新）的**画布延时录制应用**，并汇集了可高度自定义的导出功能。

## Lapsit 应用（Windows）

一个轻量的桌面应用，不需要 Artikit作为前置。

在 [Releases](../../releases) 中下载。

- **自动更新**：启动时向 GitHub 查询是否有新版本，安装包经过签名校验。

## 编译 Lapsit 应用

需要 Rust（stable）、Node 20+ 和 WebView2。

```powershell
cd app
npm install
npm run app:dev       # 先编录制服务当 sidecar，再开发模式启动
npm run app:build     # 发布版安装包：app\src-tauri\target\release\bundle\nsis\Lapsit_*_x64-setup.exe
```

## 命令行

需要 Rust（stable）和一个带 libx264 的 ffmpeg（PATH ，或用 `--ffmpeg` 指定）。

```powershell
cargo build --release
# 开启录制服务（发布版没有控制台窗口，日志位于 %LOCALAPPDATA%\Artikit\Lapsit\recorder.log）
.\target\release\lapsit-recorder.exe
.\target\release\lapsit.exe status
.\target\release\lapsit.exe watch          # 实时查看存帧和暂停
.\target\release\lapsit.exe windows        # 可以录制的画布
.\target\release\lapsit.exe start --window 123456   # 指定窗口录制
.\target\release\lapsit.exe start --doc sky.psd --doc moon.psd   # 只录制这两张画
.\target\release\lapsit.exe artworks
.\target\release\lapsit.exe export <作品 id 或文件名> -o out.mp4 --target 30 --aspect 9:16
.\target\release\lapsit.exe shutdown
```

### Photoshop 插件

需要 Photoshop 2023（24.2）或更新。

Lapsit 应用：在“设置 → Photoshop 插件”里点击“安装插件”。
（日志位于 `%LOCALAPPDATA%\Artikit\Lapsit\ps-plugin-install.log`），并给出“插件文件夹”：用管理员身份的 PowerShell 进入
这个文件夹（安装目录下的 `ps-plugin`，右键 Lapsit 快捷方式 →“打开文件所在的位置”也能找到安装目录），运行
`powershell -NoProfile -ExecutionPolicy Bypass -File .\install-sideload.ps1 -Recorder ..\lapsit-recorder.exe` 手动安装。

仓库：

```powershell
.\ps-plugin\package.ps1     # 打出 target\lapsit-ps-plugin.ccx
```

双击 `.ccx` 用 Creative Cloud 安装，或者用命令行：

```powershell
& "C:\Program Files\Common Files\Adobe\Adobe Desktop Common\RemoteComponents\UPI\UnifiedPluginInstallerAgent\UnifiedPluginInstallerAgent.exe" /install target\lapsit-ps-plugin.ccx
```

Photoshop 不是用 Creative Cloud 装的话，上面两种都会失败。此时需要用管理员身份的 PowerShell 运行
`powershell -NoProfile -ExecutionPolicy Bypass -File ps-plugin\install-sideload.ps1`，它会把插件复制到 UXP 的外部插件目录，
并在 `C:\ProgramData\Adobe\UXP\PluginsInfo\v1\PS.json` 里登记。

开发时也可以在 PS 的“首选项 → 增效工具”里打开开发者模式，用 UXP Developer Tool 直接加载 `ps-plugin` 文件夹。
装好后重启 PS，菜单“增效工具 → Lapsit”打开状态面板，显示是否连上录制服务、是否正在录制。

设置位于 `%LOCALAPPDATA%\Artikit\Lapsit\config.json`：帧仓库位置 `store_dir`、绑定的软件和画布区域 `bindings[].crop`
（相对窗口的 0–1 坐标，不设置会录制整个窗口）、空闲多久暂停、黑名单应用、插件 `plugin.enabled` / `plugin.max_edge`（插件取图的长边上限，默认 3072）/ `plugin.krita_port`（默认 47811）/ `plugin.krita_pace`（Krita 取帧时机：`smooth`、`balanced`、`frames`）等。

同一个软件打开多张画布时，自动录制默认录制位于前台的画布，每张画布各各自录制进自己的作品。
也可以录制选定的几张：桌面应用在主窗口点击“开始录制”或“录制范围”时勾选，命令行 `lapsit start --doc`。

## 开发

```sh
cargo test --workspace          # 有 ffmpeg 时会跑真实导出的端到端测试；有 Node 22+ 时会让插件代码连真的录制服务
cd app && npm test && cd src-tauri && cargo test   # 应用：前端单测、后端单测
node --test ps-plugin/test/lapsit.test.js   # 插件逻辑单测
python -m unittest discover -s krita-plugin/test   # Krita 插件逻辑单测
cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc   # 在 Linux 上检查 Windows 代码
```

## 许可证

本项目基于 **GNU General Public License v3.0** 发布，详见 [LICENSE](LICENSE)。
