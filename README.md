# Lapsit

Artikit 的延时录制模块：画画时在后台安静地录，只存画面有变化的帧，画完一键导出延时视频。

- **几乎不占资源**：不录视频流，画面有变化才存一帧；没输入、切到别的软件时自动暂停，暂停时连画面都不读，几乎不占 CPU。
- **录制不会丢**：以作品为单位，同一张画跨天、多次打开自动接成一条时间线；追加写入，崩溃或断电后下次启动自动修好接着录。
- **录完还能改**：录的时候按原画质存，片长、画幅、倍速、首尾停留都在导出时定，可以反复导出不同版本。
- **给其他模块用**：Tallyit 拿活跃时长，Blinkit 按时间取帧做新旧对比，Replayit 复用导出管线。

方案和调研见 [Lapsit 延时录制：调研与架构方案](https://claude.ai/artifact/DHCK1LhbyaZ67Q2V8LQuQU)，代码结构见 [ARCHITECTURE.md](ARCHITECTURE.md)。

## 现在能做什么（MVP，仅 Windows）

- 录制服务 `lapsit-recorder`：后台进程，打开已绑定的绘画软件（默认 Photoshop、SAI2、CSP、Krita）并打开文档时自动开录，
  从窗口标题认出是哪张画，换文档自动换作品，关掉窗口自动结束。
- Photoshop 插件（`ps-plugin/`）：装上以后录 PS 时直接读画布的合成图，只有画布本身，不带界面，缩放、平移也不影响；
  插件没连上时自动退回窗口录制。
- 命令行 `lapsit`：查看状态、开始 / 停止 / 暂停、删掉最近几分钟、列出作品、导出 MP4 或 GIF。
- 界面、SAI2 读内存、CSP / Procreate 导入在后面的版本做。

## 在 Windows 上试

需要 Rust（stable）和一个带 libx264 的 ffmpeg（放在 PATH 里，或用 `--ffmpeg` 指定）。

```powershell
cargo build --release
# 开录制服务（发布版没有控制台窗口，日志在 %LOCALAPPDATA%\Artikit\Lapsit\recorder.log）
.\target\release\lapsit-recorder.exe
# 打开 Photoshop 和一个文档，画几笔
.\target\release\lapsit.exe status
.\target\release\lapsit.exe watch          # 实时看存帧和暂停
.\target\release\lapsit.exe artworks
.\target\release\lapsit.exe export <作品 id 或文件名> -o out.mp4 --target 30 --aspect 9:16
.\target\release\lapsit.exe shutdown
```

开着 Photoshop 时内存可能不够并行编译（rustc 报 memory allocation failed），用 `cargo build --release -j 1`。

### 装 Photoshop 插件

需要 Photoshop 2023（24.2）或更新。

```powershell
.\ps-plugin\package.ps1     # 打出 target\lapsit-ps-plugin.ccx（CI 的 Windows 任务也会产出这个文件）
```

双击 `.ccx` 用 Creative Cloud 安装，或者用命令行：

```powershell
& "C:\Program Files\Common Files\Adobe\Adobe Desktop Common\RemoteComponents\UPI\UnifiedPluginInstallerAgent\UnifiedPluginInstallerAgent.exe" /install target\lapsit-ps-plugin.ccx
```

Photoshop 不是用 Creative Cloud 装的话，上面两种都会失败（找不到 Creative Cloud）。这时用管理员身份的 PowerShell 运行
`powershell -NoProfile -ExecutionPolicy Bypass -File ps-plugin\install-sideload.ps1`：它把插件复制到 UXP 的外部插件目录，
并在 `C:\ProgramData\Adobe\UXP\PluginsInfo\v1\PS.json` 里登记（原文件先备份）。

开发时也可以在 PS 的“首选项 → 增效工具”里打开开发者模式，用 UXP Developer Tool 直接加载 `ps-plugin` 文件夹。
装好后重启 PS，菜单“增效工具 → Lapsit”能打开状态面板，显示是否连上录制服务、是否在录。录制服务的日志里会有“PS 插件连上了”。

录制服务不用常驻：PS 启动时插件连不上它，就自己把它拉起来（第一次 PS 会弹确认框，可以选记住）；
绑定的软件都关掉 2 分钟后它自己退出（`config.json` 里的 `exit_after_idle_secs`，0 表示一直运行）。
插件从安装脚本写的 `recorder.json` 知道 exe 在哪（默认是仓库里的 `target\release\lapsit-recorder.exe`，
可以用 `install-sideload.ps1 -Recorder <路径>` 指定）；录制服务每次连上也会把自己的位置告诉插件。
拒绝了确认框也没关系，面板上有“启动录制服务”按钮。

设置在 `%LOCALAPPDATA%\Artikit\Lapsit\config.json`：帧仓库位置 `store_dir`、绑定的软件和画布区域 `bindings[].crop`
（相对窗口的 0–1 坐标，不设就录整个窗口）、空闲多久暂停、黑名单应用、插件 `plugin.enabled` / `plugin.max_edge`（插件取图的长边上限，默认 3072）等。

## 开发

```sh
cargo test --workspace          # 有 ffmpeg 时会跑真实导出的端到端测试；有 Node 22+ 时会让插件代码连真的录制服务
node --test ps-plugin/test/lapsit.test.js   # 插件逻辑的单测
cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc   # 在 Linux 上也能检查 Windows 代码
```

## 许可证

GPL-3.0-or-later。发布时附带的 ffmpeg 是带 x264 的 GPL 版本，随发布附上 ffmpeg 的源码获取方式和许可证。
