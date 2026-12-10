# Lapsit 架构

这份文档讲代码怎么组织、一帧怎么从绘画软件走到视频里、数据存在哪里。为什么这样设计（和 Procreate、CSP、Krita、OBS 等的对比）在
[调研与架构方案](https://claude.ai/artifact/DHCK1LhbyaZ67Q2V8LQuQU) 里。

## 整体

Cargo 工作区，三个 crate，加上桌面应用、PS 插件和 Krita 插件：

```
crates/
  lapsit-core/       平台无关，全部有单测：帧、变化门、录制状态、帧仓库、导出计划、ffmpeg、IPC 消息
  lapsit-recorder/   录制服务（独立后台进程）：窗口捕获、主循环、写入线程、本地 IPC
  lapsit-cli/        命令行 `lapsit`：控制录制服务、列作品、导出
app/                 Lapsit 桌面应用（Tauri 2 + 原生 TypeScript，和 Peekit 一样）
  src/               界面：录制、作品库、作品详情和导出、设置
  src-tauri/         后端，单独的 Cargo 工作区（不在根工作区里），依赖 lapsit-core
ps-plugin/           Photoshop UXP 插件：直接读画布，发给录制服务
krita-plugin/        Krita Python 插件：直接读画布，发给录制服务
```

### 桌面应用

应用是录制服务的遥控器加作品库，不参与录制：

- 录制状态和控制：连录制服务的 IPC，订阅 `state`、`frame_saved`、`session_closed` 事件；连不上时每 1.5 秒重试。
  “启动录制服务”用分离进程拉起随应用安装的 `lapsit-recorder.exe`（Tauri sidecar），应用关掉后录制服务照常运行。
- 作品库：只读打开帧仓库（`lapsit-core::store`），缩略图和帧通过 Tauri 的 asset 协议直接读文件。
  重命名、合并、删除作品直接改仓库；正在录的会话不能删或合并。
- 导出：在应用进程里调 `lapsit-core` 的导出（可取消），ffmpeg 按顺序找：设置里指定的、应用下载的、系统 PATH 上的。
  应用里可以一键下载 ffmpeg（固定版本，校验 sha256，只解出 ffmpeg.exe 和 LICENSE）。
- 设置：改的是录制服务的 `config.json`；录制服务空闲时自动重启生效，正在录时等这段结束再重启。
  开机启动写 HKCU Run；PS 插件安装用 UAC 提权跑 `ps-plugin/install-sideload.ps1`。
- Artikit：启动时在 `%APPDATA%\Artikit\apps\lapsit.json` 登记自己；录制服务往 `status/lapsit.json` 写磁贴状态。
  没装 Artikit 也完整可用。带 `--pause`、`--resume`、`--stop`、`--start` 启动时直接转给录制服务，不开界面；
  带 `--open-artwork <作品 id>` 打开那张作品的窗口（Artikit 小组件点作品时用）。
- Artikit 小组件摘要：录制服务把最近 24 张作品（封面长边 480、8 张过程帧）、最近 400 天按小时的绘画时长和正在录的作品
  写到 `shared/lapsit/feed.json` 和 `shared/lapsit/thumbs/`（`crates/lapsit-recorder/src/feed.rs`）。启动、换作品、会话结束、
  录制中每分钟写一次；应用重命名、合并、删除作品后和启动时也写一次。格式和校验在 Artikit 仓库 `src/widgets/lapsit-feed.ts`。
- 自动更新：见下面“自动更新和发版”。

录制服务是单独的进程，不跟启动器一起：启动器关掉、更新或崩溃时照常录。它只做采集和写盘，功能少、改动少，所以稳定。
导出不在录制服务里做，ffmpeg 只在导出时启动。

## 一帧怎么走

```
绘画软件窗口
  │ Windows Graphics Capture，窗口内容变化时回调（capture.rs）
  │ 系统支持时让系统把更新压到每 250ms 最多一次（Win11 24H2 起），不支持就自己限流
  │ （自己限流时，停笔前最后不到 250ms 的变化要等下一次画面变化才收到，已知限制）
  │ 只拷贝绑定里设的画布区域（GPU 上裁好再读回），不录光标和黄框
  │ 暂停时主循环把帧槽的 wanted 关掉，回调里直接返回，不从显卡读回
  ▼
最新帧槽（sink.rs）          只留最新一帧，主循环忙时中间的帧被覆盖，不排队
  ▼
主循环（service.rs）
  │ 录制状态（core/activity.rs）：没输入 2 分钟、绘画软件不在前台、黑名单应用在前台 → 暂停，暂停时不收帧
  │ 变化门（core/gate.rs）：缩成 128×128 灰度和上一张存下的比，变化格子少于 2 个就丢；
  │   离上一张不到 2 秒的先放在待收位上，心跳时到了间隔再收，所以停笔那一刻的画面不会丢
  ▼
写入线程（writer.rs，后台优先级）
  │ 长边超过 3840 才缩小 → JPEG 90；再出一张 256px 小图
  │ 队列满了（磁盘太慢）就丢这一帧，绝不阻塞主循环
  ▼
帧仓库（core/store.rs）
```

主循环用 `crossbeam_channel::select!` 等三样东西：新画面、IPC 请求、500ms 心跳。心跳里检查窗口还在不在、标题变没变（换了文档就结束旧作品的会话、
开新作品的会话，捕获不停）、输入和前台情况；没在录的时候每 2 秒找一次已绑定软件的窗口，认得出文档就自动开录。
标题变成别的文档或认不出的样子，要保持 3 秒（`title_settle_ms`）才换作品或停录：PS 的标题偶尔会闪成“Adobe Photoshop 2027”。
这 3 秒里送来的画面只留最新一张先压着，定下来以后交给对应的会话。只是缩放比例、图层名变了的话，还是同一张画，不用等。
选了录制范围时，切到范围外的画布马上暂停（不等 3 秒），切回范围内的画布接着录（见“多开文档与录制范围”）。
标题稳定前插件已经跟到了另一张画、标题却又闪回原来的文档时，压着的那帧是另一张画的，直接丢掉，不进原来的作品。
用户手动停掉后，同一个窗口里的同一张画不会马上又被自动开录，换了文档或重开软件才会。
心跳里也看捕获线程还在不在：系统休眠醒来、显卡驱动重置时它可能自己停掉，这时结束当前会话，过约 10 秒自动开录再接上（同一张画多一次会话）。
发布版不用 `panic = "abort"`，某个线程崩了不会拖垮整个服务；崩溃信息由 panic hook 写进日志。

## SAI 来源

SAI 没有插件接口，窗口捕获录到的画面会跟着缩放、旋转、翻转视图跳。`sai.rs` 改为直接读 SAI 进程内存里的画布，
做法和内存布局照搬 cromachina 的 [art-timelapse](https://github.com/cromachina/art-timelapse)（GPL-3.0，`src/art_timelapse/sai.py`），
用 Rust 重写放进录制服务，不带 Python：

```
开始录 SAI 的窗口
  │ 窗口 → 进程 ID → OpenProcess（只读：PROCESS_VM_READ）→ exe 的 MD5 查适配表（KNOWN）
  │ 不在表里 / 打不开 / 画布列表里找不到标题里的那张画 / 试读一张比例不对 → 退回窗口捕获（日志记原因和 MD5）
  ▼
读画布线程（lapsit-sai，后台优先级）
  │ 在录、没暂停时每 sai.poll_ms（默认 1 秒）看一眼：上次读之后有键盘鼠标输入，或者离上次读超过 3 秒，才读
  │ 每次都重新走一遍画布链表，按服务告诉的文档名（窗口标题认出来的）挑画布，所以切画布不用重开
  │ SAI2：画布有 11 级显示缓存（逐级减半），取长边不超过 sai.max_edge（默认 3072）的最大一级，
  │   按 256×256 的块拼起来；没分配的块是空白，填白色。SAI1：一整块带边距的缓冲，裁掉边距
  ▼
和窗口捕获同一个帧槽（BGRA），后面变化门、写入、仓库都一样。会话来源记 `sai-canvas`，导出时和 PS 插件帧一样算画布帧
```

`WithSai` 包在 `WithPlugin` 外面：不是 SAI 的窗口原样交给里面。SAI 退出时读画布线程结束并关掉帧槽，服务按窗口关闭处理；
连续读失败 10 次（比如 SAI 改了内存）线程也结束，服务过一会儿重开捕获，这时会重新判断，可能退回窗口捕获。

适配新版本：在 art-timelapse 的 `sai.py` 里找到新版本的 MD5、`session_offset` 和画布字段偏移，加进 `KNOWN`。

## Photoshop 插件来源

窗口捕获录的是 PS 窗口：带工具栏和面板，缩放、平移时画面整个跳。插件（`ps-plugin/`）改为直接读文档的合成图：

```
PS 里画了一笔 → 历史记录变了（historyStateChanged 通知；另外每秒看一眼当前文档和历史记录兜底）
  │ lapsit.js：只在服务说“在录”、并且当前激活的就是那个文档时取；每次至少等 300ms 让一笔画完，两次之间至少隔 gate.min_interval_ms
  ▼
executeAsModal + imaging.getPixels：整张画布的合成图，sRGB 8 位，按缩略层级缩到长边不超过 plugin.max_edge（默认 3072）
  │ 一条 JSON（尺寸、通道数、文档）+ 一条二进制消息（RGB / RGBA 像素）
  ▼
录制服务 plugin.rs：ws://127.0.0.1:47810，只认最新连上的插件，带 http(s) Origin 的连接一律拒绝（网页连不进来）
  │ RGBA 铺在白底上 → 帧
  ▼
和窗口捕获同一个帧槽，后面变化门、写入、仓库都一样
```

`WithPlugin` 包在窗口捕获外面：录 PS 时插件连着就用插件，不连着就用窗口捕获。会话中途插件连上，窗口捕获报告“被取代”，
服务换成插件；插件断开（PS 关了、插件重载），换回窗口捕获。来源一变就另起一次会话（会话上记着来源），录制状态和手动暂停照旧。
窗口截图带着界面、尺寸也和画布不同，分开放，导出时默认只用画布帧（作品里有的话），`lapsit export --all-sources` 才把窗口帧也带上。
服务会把“在录 / 暂停”推给插件，暂停时插件不取图。

PS 里开着多张画时，`app.activeDocument` 跟着用户切的选项卡或窗口变。所以服务把“这次录的是哪个文档”放进 `state` 消息
（`doc_title` 和 `doc_id`）发给插件，插件只取这张画的画面：切到别的画布时既不读画布也不发帧。服务收到帧还会再对一遍
（两边都有文档 ID 时按 ID，否则按名字，`artwork::same_document` 忽略大小写、未保存星号和 ` @ ` 后面的缩放、图层信息），
不是这张的丢掉；老版本插件没带文档信息的照收。

`doc_title` 取 PS 窗口标题里 ` @ ` 前面的完整文件名（`artwork::ps_document_name`），和插件里的 `document.title` 一致。
不能用认作品时的名字：`guess_from_title` 会把 ` - `、括号当分隔符，`角色 - 草稿.psd` 会被认成 `草稿.psd`，两边对不上，插件就一直不取图。

插件还会把 PS 里打开的文档报上来（`documents` 消息：每个文档的 ID 和名字、当前激活的是哪个，有变化才报），
服务据此给界面列出可选的画布，并用文档 ID 认画布：不同文件夹里的同名文件不会认错，另存为改了名也还是同一张。

标题刚变成另一个文档、还在等稳定的那 3 秒里，插件已经按新标题的文档取图（`pending_document`），
服务照旧先把画面压着，定下来后交给新会话，所以切标签页不会因为等标题而丢掉开头几笔。

取图尺寸按 PS 的缩略层级算：长宽逐次减半，取不超过 `plugin.max_edge`（默认 3072）的最大一层。正好是一层时 PS 直接给缓存好的平滑缩略图；
给任意尺寸（比如长边 2560）时 PS 从相邻层再缩放，实测笔画边缘有锯齿。6000×4000 的文档取到的是 3000×2000。

录制服务跟着 PS 走：插件加载时连不上（PS 刚启动，或者录制服务崩了），就用 `uxp.shell.openPath` 启动 lapsit-recorder.exe。
这需要 manifest 里的 `launchProcess` 权限（只放行 `.exe`），PS 会弹系统确认框，用户可以选记住。拉起后连上之前不再拉；
启动失败或用户拒绝后不再自动拉，面板上有按钮手动启动。exe 的位置先看插件数据目录里的 `recorder.json`（录制服务每次连上时在 config 消息里
带上自己的路径，插件存下来），没有就看安装脚本写在插件目录里的那份。录制服务这边，绑定的软件都不在运行满 `exit_after_idle_secs`
（默认 120 秒）就退出。以后录 SAI、CSP 这些没有插件的软件时，要靠 Artikit 启动器或开机自启来拉起它。

manifest 的网络权限写的是 `"domains": "all"`：写成 `ws://127.0.0.1:47810` 时 PS 2027 报 “Manifest entry not found”，拒绝连接。
插件实际只连本机的录制服务。

插件的逻辑在 `lapsit.js`，不直接碰 PS 接口（从 `index.js` 传进来），所以能在 Node 里测：`ps-plugin/test/lapsit.test.js` 用假时钟测限流、
兜底、重试和重连；`crates/lapsit-recorder/tests/plugin_js.rs` 在 Node 里跑真的 `lapsit.js` 连真的录制服务。

## Krita 插件来源

窗口捕获录 Krita 时，画面跟着缩放、旋转、翻转视图跳。Krita 插件（`krita-plugin/`，Python，Krita 5 的 PyQt5 和 Krita 6 的 PyQt6 都能跑）
和 PS 插件一样直接读文档的合成图，发给录制服务，协议和 PS 插件相同（见 `plugin.rs` 开头），只是端口不同：

```
Krita 里松开鼠标、抬笔、松开按键（QApplication 上的事件过滤器，只看类型不拦截）
  │ 落笔、撤销、菜单命令、图层面板里的操作都会有；画面没变的帧由变化门丢掉
  │ core.py：两次之间至少隔 gate.min_interval_ms；换了当前文档、开始录、恢复时马上读；最后一次输入后 3 秒再读一次（滤镜、变换）
  │ 读画布占 Krita 主线程（实测约 30ms），碰上落笔那一笔会顿一下，所以按 plugin.krita_pace（设置“取帧节奏”）分三档：
  │   smooth 流畅优先：笔按着不读，停笔 0.4 秒后读；一直画超过 4 秒时抓 0.3 秒以上的空当
  │   balanced 均衡（默认）：笔按着不读，抬笔 0.15 秒后读；一直画、满了取帧间隔时，抬笔有 60ms 空当就读
  │   frames 帧数优先：笔按着也按取帧间隔读，帧最全
  │ 档位由录制服务在 config 消息里发给插件（`pace`），换档不用重装插件
  ▼
主线程：Document.projection()（所有可见图层合起来，sRGB 8 位），只做这一步
  ▼
后台线程：平滑缩到长边不超过 plugin.max_edge，转 RGBA，一条 JSON + 一条二进制连着发（同时最多一张在处理）
  │ 读图、缩放、发送全放主线程时，真机上用鼠标画会断笔、卡顿（读图恰好碰上下一笔），所以这样拆开。ws.py 是只用标准库的 WebSocket 客户端（Krita 自带的 Python 不一定有 QtWebSockets），
  │ 掩码用全 0，几十 MB 的画面不用在 Python 里逐字节异或
  ▼
录制服务 plugin.rs：ws://127.0.0.1:47811（`plugin.krita_port`），Krita 自己的 PluginHub，和 PS 的互不顶替
```

`WithPlugin` 里每个软件一个 `PluginHub`，按进程名挑：录 krita.exe 时 Krita 插件连着就用它（来源 `krita-plugin`），
不连着用窗口捕获，中途连上、断开的处理和 PS 一样。

插件逻辑在 `core.py`，不碰 Krita 和 Qt（接口从 `extension.py` 传进来），在普通 Python 里测：`krita-plugin/test/test_core.py`
用假时钟测节奏、协议、拉起和重连；`crates/lapsit-recorder/tests/plugin_krita.rs` 用 Python 跑真的 `core.py` 和 `ws.py` 连真的录制服务。

文档 ID 用根节点的 UUID（取前 52 位，JSON 里不丢精度），文档开着期间不变。文档名是文件名（`cat.kra`），和窗口标题里认出的一样；
只认 Krita 主窗口的标题（以 “ - Krita” 结尾）：“新建图像”这类对话框在前台时，不会被当成一张画。
Krita 标题里文件名后面带着图像占用的内存（`cat.kra (3.5 MiB) * - Krita`），认作品时去掉，画着画着变了也还是同一张。
没保存的画标题里只有“[未保存]”（跟着界面语言），插件里叫“未保存画布 N”：服务这边插件连着时直接用插件报的当前文档（带 ID），
插件没连上时定下的“[未保存]”两边都照收（Krita 只有一个主窗口，插件只取当前激活的画）。

插件随 Krita 拉起录制服务：连不上时用录制服务上次告诉它的位置（存在 Krita 的设置里），没有就用安装时写的 `recorder.json`，
以分离进程启动，Krita 关了它照常运行，之后按 `exit_after_idle_secs` 自己退出。“设置 → 面板 → Lapsit 延时录制”显示连接和录制状态，
未连接时有“启动录制服务”按钮。

安装（应用“设置 → Krita 插件”，`app/src-tauri/src/krita.rs`）：复制到 `%APPDATA%\krita\pykrita`，写 `recorder.json`，
在 `%LOCALAPPDATA%\kritarc` 的 `[python]` 里写 `enable_lapsit=true`（原文件备份成 `kritarc.lapsit.bak`）。不需要管理员权限。
Krita 退出时会把设置写回 kritarc，所以 Krita 开着时不装，提示先关掉。启动时检测到 Krita 而插件没装（或旧了）会提示一次。

参考：Krita 自带的录制面板（`plugins/dockers/recorder`，LGPL-2.1）也是录画布合成图、画布有改动后按间隔取；它用的 `sigImageUpdated`
Python 拿不到，所以按输入事件触发。按松开鼠标、抬笔判断“画了一笔”的办法参考 [blender-krita-link](https://github.com/heisenshark/blender-krita-link-plugin)（GPL-3.0）。
两者的代码都没有直接用。

## 认作品

`core/artwork.rs` 从窗口标题认出是哪张画：先找像文件名的片段（.psd、.kra、.clip、.sai2……），再按各软件的标题格式猜
（PS 是“名字 @ 比例 (图层, 模式)”，其他多是“名字 - 软件名”）。只剩软件名（比如 PS 的主页）说明没打开文档，不录。
PS 的标题必须带“ @ ”才算文档，启动时弹的对话框（比如“ccx_fnft_dialog_name”）不会被当成作品。
没保存过的文档（名字里没有扩展名，比如“未标题-1”）只在同一个窗口里算同一张：PS 每次启动都从“未标题-1”重新编号，
实测把两天里两张不同的画认成了一张。所以这类文档的 key 后面加上窗口句柄，PS 重启后就是新作品；录制服务自己重启时句柄不变，还能接着录。
保存过的文件跨天、重开软件都认回同一张。
作品 id 是“进程名 + 名字（小写）”的 FNV-1a 哈希，同一张画每次都落到同一个目录。

## 多开文档与录制范围

同一个软件开着多张画时，自动开录优先选前台的文档窗口（用户正在画的那一张），其次选最大的那个；
认不出文档的窗口（软件主页、面板、对话框）不选。

录制范围决定录哪几张画：

- **不限**（自动开录、只开着一张画时开录）：每张画各录进自己的作品，切画布就换作品。
- **选定**：只录选中的画布（可以多选），切到范围外的画布马上暂停（`paused` / `other_document`），切回范围内的接着录，
  换了画布就换作品。会话状态 `scope` 是当前的范围。

`windows` 请求列出可选的画布：PS 插件连着时每个打开的文档一条（带 `doc_id`，选项卡模式下它们同在一个窗口里），
否则每个窗口一条。`start` 带 `documents` 就是选定范围；已经在录同一个软件时再发，只改范围，不打断会话。
`start` 只给 `window`（另一个窗口）会结束当前会话、从那个窗口另起一次（手动暂停保留），开不起来就恢复原来的录制。
浮动的文档窗口里，用户点到另一个装着范围内画布的窗口时，服务改录那个窗口。

桌面应用主窗口：开着两张以上画布时，“开始录制”先让用户勾选；录制中点状态区的“录制范围”改选。
命令行是 `lapsit windows`、`lapsit start --window <句柄>` 和 `lapsit start --doc <文档名>`（可以给多次）。

## 帧仓库

默认在 `%LOCALAPPDATA%\Artikit\Lapsit\store`（C 盘），`config.json` 里的 `store_dir` 可以改到别的盘。

```
store/
  .lock                          写入方的仓库锁
  artworks/<作品 id>/
    artwork.json
    sessions/<开始时间 UTC>/
      session.json               closed=false 表示还在录或上次没正常结束
      index.jsonl                每帧一行：seq、时间、活跃时长、变化比例、是否视图跳动、尺寸
      frames/000001.jpg
      thumbs/000001.jpg
```

不丢数据的几条规矩：

- 帧图片先写 `.tmp`、刷盘、再改名；索引在图片之后追加并刷盘。所以索引里有的帧一定有文件。
- `session.json` 也是写临时文件再改名；暂停时和每分钟写一次活跃时长。
- 录制服务启动时拿仓库锁（`File::try_lock`，进程崩溃时系统自动释放），然后修复所有 closed=false 的会话：
  删 `.tmp`、去掉索引末尾的半行和没有文件的帧、补上结束时间。拿不到锁说明已经有一个录制服务在写。
- 命令行和其他模块用 `Store::open_read_only`，不拿锁、不修复，录制中也能读到已经写完的帧。

活跃时长按会话记在每帧上（会话内累计，按抓帧那一刻算），读的时候 `Store::frames` 把各次会话接起来，累计到整个作品。
自动因为没输入而暂停时，活跃区间结束在最后一次输入那一刻，等待的那 2 分钟不算。

## 导出

`core/plan.rs` 算导出计划，`core/ffmpeg.rs` 跑 ffmpeg：

1. 选帧：可按时间范围；作品里有 PS 插件读的画布帧时只用画布帧（`prefer_canvas`，默认开）；可跳过视图跳动帧（最后一帧总保留）。
2. 片长：给目标总时长（含首尾停留），或按倍速。帧太多放不下时按活跃时间均匀抽帧，`early_density > 1` 时开头更密；首尾帧一定保留。
3. 每帧显示时长 = 1/fps + 剩余时长按“到下一帧的活跃时间”分配，单帧权重封顶在中位数的 4 倍（反复缩放看图的那段不会拖很久）。
4. 开头可先放成图（`hold_start`），结尾成图停留（`hold_end`）。
5. 写 ffconcat 清单（每帧一行路径加时长），ffmpeg 直接读仓库里的 JPEG，不复制、不先合成中间文件。
6. 滤镜：缩放到画幅，空白处模糊垫底或纯色，`fps` 转成固定帧率；视频再从 JPEG 的 BT.601 全范围转成 BT.709 有限范围并照此标注
   （显卡编码器不转的话会照搬全范围，部分播放器显示发灰）；GIF 用 palettegen / paletteuse。
7. 编码器按 NVENC → QSV → AMF → libx264 的顺序试，失败就换下一个；`-progress pipe:1` 读进度。
   libx264 限 4 个线程、前瞻 10 帧，滤镜也限 4 个线程：默认按核数开线程，3000×2000 时 ffmpeg 要占 1.5 GB 左右，
   开着 PS 时实测申请内存失败；限制后测得约 0.9 GB。
8. 输出用 `-t` 截到计划的片长：清单末尾重复了最后一帧，ffmpeg 6 需要它才算上最后一帧的时长，7 以后会把它也算进片长。

## 自动更新和发版

和 Peekit 同一套：`tauri-plugin-updater`（系统 TLS），`app/src/updater.ts` 是状态机（Tauri 的调用从外面传进来，方便单测），
`app/src/update.ts` 接线。启动 5 秒后、之后每 12 小时读一次更新清单：正式版读
`https://github.com/igous36/Lapsit/releases/latest/download/latest.json`，测试版先读 `releases/download/beta/latest.json`。
地址和验签公钥写在 `app/src-tauri/tauri.conf.json`，前端改不了；公钥和 Peekit 的一样，两个应用共用一把私钥。
有新版本时顶栏出现“更新到 x.y.z”、“设置”标签上亮蓝点，每个版本第一次发现时弹一次提示；用户点了才下载。

Lapsit 比 Peekit 多一步：安装包里有 `lapsit-recorder.exe`，录制服务在运行时安装程序覆盖不了它。所以下载完、交给安装程序之前
（`update.rs` 的 `update_prepare`）：取消正在进行的导出，在数据目录写 `updating.json`（记下录制服务之前在不在运行），
再让录制服务退出（正在录的会话正常结束；界面上正在录时先确认）。安装期间 PS 插件连不上会重新拉起录制服务，
所以录制服务启动时看到 5 分钟内的 `updating.json` 就直接退出（`config::update_in_progress`）。安装程序是 passive 模式，
装完自动重新打开 Lapsit；新版启动时删掉标记，之前在运行就把录制服务拉起来。安装程序没起来（`update_abort`）也走同样的收尾。

发版步骤（README 的“发版”）：

1. 改 `app/package.json`、`app/src-tauri/Cargo.toml`、`app/src-tauri/tauri.conf.json` 里的版本号。
2. `cd app && npm run release`：编发布版录制服务，签名打包，生成 `src-tauri/target/release/bundle/latest.json`。
3. 把 NSIS 安装包和 `latest.json` 传到 GitHub Release，设为 Latest；同一个 `latest.json` 用 `--clobber` 再传到 `beta` 这个预发布 Release。

更新自测：用旧版本带 `LAPSIT_UPDATE_PROBE=check|download|install` 启动，每一步打到终端（前缀“[更新自测]”）。

## IPC

本地 socket（Windows 上是命名管道 `artikit-lapsit-recorder.sock`），一行一个 JSON，消息定义在 `core/protocol.rs`：
`status`、`start`、`windows`、`stop`、`pause`、`resume`、`drop_recent`、`frame_at`、`subscribe`、`shutdown`。
`start` 可以带 `window`（窗口句柄，见 `windows`）指定录哪个窗口、`documents` 指定录制范围；`windows` 列出可选的画布。
`subscribe` 之后这个连接持续收到事件：`state`（Kit 和磁贴）、`frame_saved`、`session_closed`（带活跃区间，Tallyit 用）。

## 日志

录制服务没有控制台窗口，日志在 `<数据目录>/recorder.log`（UTF-8 带 BOM，超过 1 MB 清空重写）：启动、开始和结束录制、换作品、
每次状态变化（录制中、各种原因的暂停）、写盘跟不上丢帧、捕获出错。

## 测试

- `lapsit-core` 的单测覆盖帧缩放、变化门（含停笔前最后一笔、撤销回去）、录制状态（含空闲退时）、仓库（跨会话接续、崩溃修复、仓库锁、删最近几分钟）、
  导出计划（片长、抽帧、封顶）、ffmpeg 参数和进度解析。
- `crates/lapsit-core/tests/export.rs`：真的跑 ffmpeg 导出 MP4 和 GIF，检查片长；机器上没有 ffmpeg 时跳过。
- `crates/lapsit-recorder/tests/service.rs`：假窗口、假捕获，真主循环、写入线程、仓库和 IPC，走一遍自动开录、存帧、换文档、失焦暂停、
  手动停止不重开、关窗口结束、取帧、退出；还有多开窗口时前台优先和指定窗口切换。
- `crates/lapsit-recorder/tests/plugin.rs`：测试里用 WebSocket 客户端扮演插件，走一遍插件先连上再开录、存画布帧、暂停时通知插件停、
  插件断开退回窗口捕获、重连换回插件、网页来源被拒，以及切到别的画布（别的文档）时插件发来的帧被丢掉。
  `plugin_js.rs` 用 Node 跑真的插件代码连录制服务（没有 Node 22+ 时跳过）。
- `crates/lapsit-recorder/tests/plugin_krita.rs`：用 Python 跑真的 Krita 插件代码（`core.py`、`ws.py`）连录制服务，PS 和 Krita 两个端口同时开着，
  走一遍插件取代窗口捕获、上报文档、断开退回窗口捕获，以及没保存的画（没有 Python 3 时跳过）。
  `krita-plugin/test/test_core.py` 是插件逻辑的单测。
- Windows 专有代码（`capture.rs`、`platform.rs` 的 Windows 部分）只能在 Windows 上跑；CI 在 windows-latest 上编译并跑全部测试，
  真实捕获要在装了绘画软件的机器上手动试（见 README）。
