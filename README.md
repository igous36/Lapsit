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
- 命令行 `lapsit`：查看状态、开始 / 停止 / 暂停、删掉最近几分钟、列出作品、导出 MP4 或 GIF。
- 界面、PS 插件、SAI2 读内存、CSP / Procreate 导入在后面的版本做。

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

设置在 `%LOCALAPPDATA%\Artikit\Lapsit\config.json`：帧仓库位置 `store_dir`、绑定的软件和画布区域 `bindings[].crop`
（相对窗口的 0–1 坐标，不设就录整个窗口）、空闲多久暂停、黑名单应用等。

## 开发

```sh
cargo test --workspace          # 有 ffmpeg 时会跑真实导出的端到端测试
cargo clippy --workspace --all-targets --target x86_64-pc-windows-msvc   # 在 Linux 上也能检查 Windows 代码
```

## 许可证

GPL-3.0-or-later。发布时附带的 ffmpeg 是带 x264 的 GPL 版本，随发布附上 ffmpeg 的源码获取方式和许可证。
