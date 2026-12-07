# Lapsit

Artikit 的延时录制模块：画画时在后台安静地录，只存画面有变化的帧，画完一键导出延时视频。

- **几乎不占资源**：不录视频流，画面有变化才存一帧；没输入、切到别的软件时自动暂停，暂停时连画面都不读，几乎不占 CPU。
- **录制不会丢**：以作品为单位，同一张画跨天、多次打开自动接成一条时间线；追加写入，崩溃或断电后下次启动自动修好接着录。
- **录完还能改**：录的时候按原画质存，片长、画幅、倍速、首尾停留都在导出时定，可以反复导出不同版本。
- **给其他模块用**：Tallyit 拿活跃时长，Blinkit 按时间取帧做新旧对比，Replayit 复用导出管线。

方案和调研见 [Lapsit 延时录制：调研与架构方案](https://claude.ai/artifact/DHCK1LhbyaZ67Q2V8LQuQU)，代码结构见 [ARCHITECTURE.md](ARCHITECTURE.md)。

## Lapsit 应用（仅 Windows）

一个轻量的桌面应用（Tauri，安装包几 MB，不含 ffmpeg），装上就能用，不需要 Artikit：

- **录制**：显示录制服务在录哪张画、活跃时长、帧数、画面来源和最新一帧；暂停 / 继续 / 停止，撤回最近 1、5、10 分钟。
  同一个软件开着多张画时，开始录制前可以勾选要录的画布（可多选）；录制中也能改选“录制范围”。只录选中的画布，切到别的画布时自动暂停，不会混进来。
- **作品**：作品网格（封面、活跃时长、帧数、占用）；点进去拖动回看、播放，看每次录制记录；重命名、合并到另一张作品
  （没保存的文档后来存成文件、被认成两张画时用，以后再录到它也会接过去）、删除作品或某一次录制。
- **导出**：MP4 / GIF；目标时长或倍速；画幅（原始、16:9、9:16、1:1、4:5）、长边、帧率、首尾停留、留白模糊或纯色、时间范围；
  跳过视图跳动帧、起稿阶段保留更多帧、仅软件编码；实时预估用多少帧和尺寸；进度条，可以取消；导完直接播放或打开文件夹。
- **设置**：绑定的绘画软件（自动录制开关、框选画布区域）、无输入多久暂停、切走时暂停、隐私应用、帧仓库位置（可以连同已有作品一起搬）、
  存帧间隔和画质、开机启动录制服务（录 SAI、CSP 用）、一键安装 / 更新 Photoshop 插件、ffmpeg（找系统的，或下载 gyan.dev 的
  essentials 版并校验 sha256，或手动指定）、浅色 / 深色、关窗缩到托盘。
- **托盘**：图标跟着录制状态变，菜单里暂停、继续、停止。
- **Artikit**：装了 Artikit 时自动登记，主页上能放 Lapsit 的小组件：录制（计时或画布，带暂停 / 继续）、近期作品、绘画过程、
  绘画时长、绘画年历、软件分布。点作品直接打开 Lapsit 里那张。
- **自动更新**（和 Peekit 一样）：启动时向 GitHub 查询有没有新版本，有的话右上角出现“更新到 x.y.z”。点了才下载，安装包经过签名校验；
  安装时录制服务先退出，装好后 Lapsit 和录制服务都自动重新打开。设置里可以关掉自动检查，也能手动检查。

录制本身在独立的后台进程 `lapsit-recorder` 里（随应用安装），关掉 Lapsit 窗口照常录，平时不用开着应用。

## 命令行和录制服务

- 录制服务 `lapsit-recorder`：后台进程，打开已绑定的绘画软件（默认 Photoshop、SAI2、CSP、Krita）并打开文档时自动开录，
  从窗口标题认出是哪张画，换文档自动换作品，关掉窗口自动结束。
- Photoshop 插件（`ps-plugin/`）：装上以后录 PS 时直接读画布的合成图，只有画布本身，不带界面，缩放、平移也不影响；
  插件没连上时自动退回窗口录制。
- Krita 插件（`krita-plugin/`）：装上以后录 Krita 时直接读画布的合成图，缩放、旋转、翻转视图都不影响；
  插件没连上时自动退回窗口录制。在 Lapsit 的“设置 → Krita 插件”里一键安装（先关掉 Krita，不需要管理员权限）。
- SAI：录 SAI2（和 SAI1）时直接从 SAI 进程内存里读画布，同样只有画布本身，缩放、旋转、翻转视图都不影响。
  做法和内存布局来自 cromachina 的 [art-timelapse](https://github.com/cromachina/art-timelapse)（GPL-3.0），按 exe 的 MD5 认版本；
  版本不在适配表里、或者读出来的数据不对时，自动退回窗口录制，日志里记下 exe 的 MD5。
- 命令行 `lapsit`：查看状态、开始 / 停止 / 暂停、删掉最近几分钟、列出作品、导出 MP4 或 GIF。
- CSP / Procreate 导入在后面的版本做。

## 编 Lapsit 应用

需要 Rust（stable）、Node 20+（18.18 以上也行）和 WebView2（Windows 10/11 自带）。

```powershell
cd app
npm install
npm run app:dev       # 先编录制服务当 sidecar，再开发模式启动
npm run app:build     # 发布版安装包：app\src-tauri\target\release\bundle\nsis\Lapsit_*_x64-setup.exe
```

开着 Photoshop 时内存紧张，先 `$env:CARGO_BUILD_JOBS=1`。界面也能在浏览器里调（`npm run dev`，用假数据，
地址参数 `?state=recording|paused|idle|off`、`?ffmpeg=0`、`?empty`、`?update`（有新版本）、`?update=fail`）。

### 发版

自动更新的安装包要签名。私钥不在仓库里，和 Peekit 共用一把（默认 `~/.tauri/peekit-updater.key`，公钥在
`app/src-tauri/tauri.conf.json`）。私钥丢了，已经装上的 Lapsit 就再也收不到更新，务必备份。

```powershell
cd app
npm run release       # 编录制服务 + 签名打包 + 生成 app\src-tauri\target\release\bundle\latest.json
```

把 NSIS 安装包和 `latest.json` 传到 GitHub Release，设为 Latest；应用读的是 `releases/latest/download/latest.json`，
所以仓库要是公开的。同一个 `latest.json` 再传到测试版通道（`gh release upload beta latest.json --clobber`），
装了测试版（版本号像 `0.3.0-beta.1`）的人才能升上来。没有私钥时 `npm run app:build` 照常能用，只是安装包不带更新签名。

发版前用旧版本带 `LAPSIT_UPDATE_PROBE=download` 启动：检查、下载、验签，每一步打到终端，不安装（`check` 只检查，`install` 直接安装）。

## 只用命令行试

需要 Rust（stable）和一个带 libx264 的 ffmpeg（放在 PATH 里，或用 `--ffmpeg` 指定）。

```powershell
cargo build --release
# 开录制服务（发布版没有控制台窗口，日志在 %LOCALAPPDATA%\Artikit\Lapsit\recorder.log）
.\target\release\lapsit-recorder.exe
# 打开 Photoshop 和一个文档，画几笔
.\target\release\lapsit.exe status
.\target\release\lapsit.exe watch          # 实时看存帧和暂停
.\target\release\lapsit.exe windows        # 可录的画布（PS 插件连着时每个打开的文档一条）
.\target\release\lapsit.exe start --window 123456   # 录指定窗口
.\target\release\lapsit.exe start --doc sky.psd --doc moon.psd   # 只录这两张画
.\target\release\lapsit.exe artworks
.\target\release\lapsit.exe export <作品 id 或文件名> -o out.mp4 --target 30 --aspect 9:16
.\target\release\lapsit.exe shutdown
```

开着 Photoshop 时内存可能不够并行编译（rustc 报 memory allocation failed），用 `cargo build --release -j 1`。

### 装 Photoshop 插件

需要 Photoshop 2023（24.2）或更新。

装了 Lapsit 应用的话，在“设置 → Photoshop 插件”里点“安装插件”（弹 UAC）。装不上时那里会显示是哪一步、什么原因
（日志在 `%LOCALAPPDATA%\Artikit\Lapsit\ps-plugin-install.log`），并给出“插件文件夹”：用管理员身份的 PowerShell 进入
这个文件夹（安装目录下的 `ps-plugin`，右键 Lapsit 快捷方式 →“打开文件所在的位置”也能找到安装目录），运行
`powershell -NoProfile -ExecutionPolicy Bypass -File .\install-sideload.ps1 -Recorder ..\lapsit-recorder.exe` 手动安装。

只用仓库、不装应用时：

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
（相对窗口的 0–1 坐标，不设就录整个窗口）、空闲多久暂停、黑名单应用、插件 `plugin.enabled` / `plugin.max_edge`（插件取图的长边上限，默认 3072，PS 和 Krita 插件共用）/ `plugin.krita_port`（默认 47811）/ `plugin.krita_pace`（Krita 取帧节奏：`smooth`、`balanced`、`frames`）等。

同一个软件开着多张画时，自动录制默认选前台的那张，之后每张画各录进自己的作品。
也可以只录选定的几张：桌面应用在主窗口点“开始录制”或“录制范围”时勾选，命令行用 `lapsit start --doc`。
选定以后切到别的画布会自动暂停，它的帧不会混进来。

## 开发

```sh
cargo test --workspace          # 有 ffmpeg 时会跑真实导出的端到端测试；有 Node 22+ 时会让插件代码连真的录制服务
cd app && npm test && cd src-tauri && cargo test   # 应用：前端单测、后端单测
node --test ps-plugin/test/lapsit.test.js   # 插件逻辑的单测
python -m unittest discover -s krita-plugin/test   # Krita 插件逻辑的单测
cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc   # 在 Linux 上也能检查 Windows 代码
```

## 许可证

GPL-3.0-or-later。发布时附带的 ffmpeg 是带 x264 的 GPL 版本，随发布附上 ffmpeg 的源码获取方式和许可证。
