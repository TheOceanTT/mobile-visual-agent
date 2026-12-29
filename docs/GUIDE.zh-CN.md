# 使用指南

[项目首页](../README.zh-CN.md) · [English](GUIDE.md)

[跟着做一次](#快速开始) · [让 AI 自己找路](#自然语言任务) · [实时视频流](#实时视频流) · [持续观察](#持续观察) · [运行测试集](#运行测试集) · [跑回归测试](#端到端测试) · [排查问题](#常见问题) · [支持哪些设备](#设备支持)

## 快速开始

**在 Codex 里用。** 如果你已经在本机打开这个项目，助手能运行终端命令并操作测试设备，可以直接发下面这段话。它会用本地中文指令执行，不需要另外配置模型密钥。

> 请用这个仓库的 Mobile Visual Agent，在已启动的简体中文 iOS 模拟器上读取系统版本。先检查 Release 程序和 Node.js 依赖是否就绪。打开「设置」首页，用本项目的 CLI 执行「打开通用，进入关于本机，读取 iOS 版本，返回两次」，最后确认「通用」可见。若使用 T3 Device 面板，请用本次会话绑定的命令。告诉我读到的版本和执行结果，不改任何设置。

**在终端里用。** 下面从零开始，所有命令都在电脑上的同一个终端里执行。准备好 Git、[rustup](https://rustup.rs/) 和 [Node.js](https://nodejs.org/) 24.x（24.15 及以上，含 npm）。操作 iOS 模拟器还需要装有 Xcode 和 iOS 模拟器运行时的 Mac。

### 1. 安装并检查

已有仓库就进入项目根目录，从第三行开始。首次构建使用仓库指定的 Rust 1.94.1。

```sh
git clone https://github.com/TheOceanTT/mobile-visual-agent.git
cd mobile-visual-agent
cargo build --release --locked
npm ci --ignore-scripts --no-audit --no-fund
MVA=./target/release/mobile-visual-agent
"$MVA" validate --case examples/settings.ios.json
```

看到 `{"steps":3,"valid":true}` 表示程序能读取这份三步用例。此时还没有操作手机。

**没有设备也能试。** 安装带 libx264 的 FFmpeg，执行 `node --test test/live.test.mjs`。测试通过本地 HTTP 和 TCP 服务把编码视频送入 Rust 运行器，模拟设备控件和模型回复，无需模型密钥。未安装 FFmpeg 时流测试会显示跳过。

### 2. 选一台设备

在 Mac 上打开 Simulator，启动一台简体中文 iPhone 模拟器。打开「设置」首页，确认看得到「通用」。接下来按所用环境 **二选一**。

**普通终端用 Argent。** 前台命令自动选择唯一可用设备。多台设备时输入编号，输入 `q` 取消。下面的函数用于本页后续示例。

```sh
mva_run() {
  "$MVA" run "$@"
}
```

脚本可用 `--device` 或 `export DEVICE=设备ID` 固定设备，命令行参数优先。需要 ID 时再执行 `./node_modules/.bin/argent run list-devices --json`。后台提交、Argent 回放、面板绑定和外部流配合设备操作仍需固定设备。

<details>
<summary><strong>T3 Device 面板用户展开这里</strong>，用下面的定义代替普通终端版本</summary>

请让助手用 `device_list` 和 `device_open` 选择模拟器，在绑定会话中打开「设置」。用返回的设备 ID 和 `agentDevice.command` 绝对路径替换下面两个占位符。这个路径只适用于当前会话。

```sh
DEVICE='替换为面板设备 ID'
PANEL='替换为本次会话的 agent-device 绝对路径'
mva_run() {
  "$MVA" run --device "$DEVICE" --panel "$PANEL" "$@"
}
```

本页的模拟器实测使用了这条路径。批量取帧需要本地 iOS 模拟器、Runner 截图、批处理和能实时读取的共享目录。

</details>

### 3. 读出 iOS 版本

先执行 `mva_run --mode probe`。看到 `"status":"pass"` 表示找到了设备。保持「设置」首页在前台，再执行下面这条命令。

```sh
mva_run --app com.apple.Preferences \
  --task '打开通用，进入关于本机，读取 iOS 版本，返回两次' \
  --expect 通用
```

手机应该回到设置首页。终端最后一行会包含以下字段，版本号随设备变化。这里省略了本次运行的 ID 和报告路径。

```json
{"status":"pass","readings":[{"label":"iOS版本","value":"26.5"}]}
```

- `readings` 是从屏幕控件读到的内容。**版本号只出现在终端输出里**，任务报告不保存读数。
- `--expect 通用` 单独核对结束时能否看到「通用」。如果读到了版本但没有回到预期页面，任务仍可能失败。
- `file` 指向本次报告。想看它点了几次、每一步是否成功，可以打开这个文件，或把输出中的 `id` 传给 `"$MVA" status "运行 ID"`。

## 原生直连

在仓库根目录执行 `cargo build --release --locked --features realtime`。只用 WDA 可省去 `--features realtime`。设备先进入测试页面。把 `APP` 设为前台应用的包名或 Bundle ID。

- **Android** 使用 `--driver scrcpy`。安装 ADB，授权 USB 调试，多台在线时传 `--device 序列号`。首次运行通过 SkyPhone 下载并校验 scrcpy-server 5.1，也可预置 `SKYPHONE_SCRCPY_SERVER`。视频和触控通道独立，静屏过期时才补取截图。
- **iPhone · 自研 Runner** 使用 [`--driver xctest`](../ios/README.md)。独立 XCTest 测试包通过同一条本机连接传输画面与手势回执，仅限已打开的前台应用。
- **iPhone · WDA** 使用 `--driver wda`。先签名并运行独占的 [WebDriverAgent](https://github.com/appium/WebDriverAgent)，将同一台设备的控制和 MJPEG 端口转到本机。默认 `MVA_WDA_URL=http://127.0.0.1:8100` 和 `MVA_WDA_MJPEG_URL=http://127.0.0.1:9100`。换机改两个地址，省略 `--device`。启动时会核对一张截图，明显不符时停止。相同画面无法证明设备身份。
- **推理** 默认 `--provider gemini` 使用 `GEMINI_API_KEY`。每轮发送带编号的整屏和文字，等待模型时最多每秒补一张变化画面。使用 `--provider compatible` 时配置支持图像的 Chat Completions 完整地址 `VISION_URL`、`VISION_MODEL` 和可选的 `VISION_TOKEN`，每轮只发决策图。不要使用真实私密数据。
- **接管** 在[快速示例](../README.zh-CN.md)的陪看页点击开始。推理中或等待批准时可以换目标。旧批准立即失效，新目标从当前页面重新规划。已发出的手势不能撤回。换过目标的任务标为 `review`，不生成回归基线。无人值守探索可用 `--save-visual-case` 替换 `--companion`，需要 macOS Vision 能唯一识别目标文字。
- **回归** 原生 v2 用例绑定应用、平台、视频尺寸、输入尺寸和方向。屏幕旋转或比例变化时中止，重新录制后再跑。回放不调用模型、不上传画面、不读控件树。用例包含真实局部截图，只在可信环境保存。仅支持全屏、无黑边的低风险点击、长按和滑动。
- **验收** 在 HTML 中查看每一步的动作前帧、回执、验收帧和耗时。JSON 保留 `target` 与 `proofRegion`。只有独立结果区域发生变化并匹配录制模板才通过。它只能验证选定区域。设备回执成功但画面未变化，回放仍然失败。退出码为通过 0、失败 1、需复核 2、错误 3、停止 4。

以下是保留的 Argent v1 用例路径。两种用例格式分别录制和回放。

## 纯视觉回归

**实验功能。** 安装 FFmpeg，设置 `GEMINI_API_KEY` 和应用包名 `APP`，在测试设备上打开目标页面。首次探索用 Gemini Live，每个动作单独写一个短句，滑动要给方向。把示例中的文字换成实际页面上的内容。

```sh
"$MVA" live --vision-only --app "$APP" --allow-screen --allow-actions --save-visual-case \
  '点击 SHOP 打开商品列表，向上滑动商品列表一次，确认出现 ITEM C 和 ITEM D，点击 CLOSE 收起，验证回到 LIVE 页面'
```

通过后将终端输出的 `visual-case.json` 路径赋给 `CASE`（使用 `--json` 时取 `visualCase`）。回到同一初始页面，以下命令无需模型密钥，也不会回退到读树。

```sh
"$MVA" run --live --vision-only --app "$APP" --visual-case "$CASE" --allow-actions
```

- 首次探索会向 Gemini 发送整屏、编号裁片及从画面识别的文字。请仅使用授权测试素材。不要同时传 `--allow-ui` 或设置 `MVA_ALLOW_UI=1`。去掉 `--save-visual-case`、加上 `--companion`，可逐步确认动作并在最后决定是否保存。
- 用例含实际画面裁片，只运行自己确认过的文件，不要公开。回放核对应用、平台和视频分辨率，重新定位目标，按录制位置核对结果。主题、语言、布局或版本变更后应重新录制。验收依据是选定的结果区域，不能保证画面上每个字段都被逐一核验。
- 动作入口面向 Android（需要本机 ADB）和 iOS 模拟器，未完成真机验收。请使用全屏、无黑边、方向固定的视频。无人值守探索需要 macOS Vision 识别唯一文字，其他主机或无文字目标需陪看确认。iPhone 真机只支持不指定应用的只读观察，鸿蒙暂不支持此模式。仅用于低风险导航，不支持文字输入和交易。
- [架构、实验数据与未验证项](VISION-ONLY.zh-CN.md)

## Gemini Live

准备好 FFmpeg 和测试设备。在 [Google AI Studio](https://aistudio.google.com/apikey) 获取有权使用 [Gemini Live](https://ai.google.dev/gemini-api/docs/live) 的 Key。下面的 zsh 命令会隐藏输入。打开待测直播间后执行。

```zsh
read -rs 'GEMINI_API_KEY?Gemini API Key: '
export GEMINI_API_KEY
"$MVA" live --allow-screen "观察直播间 30 秒，检查黑屏和闪烁"
```

- `live` 使用 `gemini-live-1`，无需配置 `VISION_*`。任务文本、定位整屏和后续选区会发送给 Google，可能产生 API 费用。`ask` 仍走原来的模型，单独的 `--live` 只选择设备视频源。
- 默认只观察。加 `--allow-ui --allow-actions` 可在当前应用内执行受控操作，允许上传过滤后的控件和操作截图。已有的 `MVA_ALLOW_*` 授权同样有效。真机操作 iPhone 需指定 `--app`。加 `--companion` 打开陪看界面，持续观察中可用文字追问最近 5 秒。
- 观察阶段复用一条 WebSocket，目标每秒最多发送一张 PNG。每次判定把选出的关键帧按时间拼成一张图，附带本地逐帧指标。模型通过工具回传结论，Rust 校验帧号、采样缺口和覆盖范围。报告里的 `summary.frames` 是本地样本数，`gemini.videoFrames` 是观察会话发送的图片数。无法据此测量设备渲染帧率。

### 等待目标出现

```sh
# 本地执行，画面和控件留在本机
"$MVA" run --app "$APP" --live --task '等待「详情」出现后点击，确认商品信息'

# 允许把操作画面和控件发给 Gemini，限授权测试数据
"$MVA" live '点击「商品」，再点击「详情」，确认商品信息' --app "$APP" --allow-screen --allow-ui --allow-actions
```

操作规划在同一目标内复用一条连接。分流单独建连。授权整屏后，Gemini 在推理、等待条件和设备回执期间持续接收变化画面，决策图和预览合计每秒最多一张。暂停时停送新预览。一次最多预排 4 个连续动作，首步前校验整组指令。上一页确认完成时可以提前定位下一目标，派发前仍查新树。主动提示只唤醒本地检查。提前安排需要原文写出 `点击「名称」` 或 `长按「名称」`，只允许精确、唯一、可操作的目标。条件有效期 100 到 5000 毫秒，本地指令默认 5 秒。接管或换任务会取消尚未派发的计划。

报告的 `uiTree` 记录读树次数、预定位缓存命中、增量更新和复用节点数。只在同一应用、画面没变且未接管时复用 350 毫秒内的树做预定位。增量传输发生在 Argent 桥接进程与 Rust 之间，设备侧仍返回整树。步骤中的 `planned`、`prefetched`、`gate` 分别记录预排数、是否提前定位和陪看确认方式。

固定用例可同时设置 `"expect":[{"label":"标题"}]` 和 `"expectAbsent":[{"label":"菜单"}]`，确认菜单收起且仍在原页面。报告中 `dispatchMs` 从步骤开始计时，`ackMs` 和 `responseMs` 从派发开始分别计到驱动回执和结果确认。这些时间段有重叠。陪看的人工确认窗口计入派发前耗时。

如果只允许上传指定区域，使用下方只读命令跳过整屏定位。示例选取屏幕中间一半高度。`--evidence` 会把关键帧保存到本地报告。

```sh
"$MVA" observe --gemini --live --allow-screen --region 0,0.25,1,0.5 --seconds 30 --task "检查直播画面是否闪烁" --evidence
```

## 一句话启动

先按上面的步骤构建程序、安装依赖，并准备 FFmpeg。使用兼容 Chat Completions、支持多图的模型。把下面的示例地址和模型名换成自己的配置，需要认证时在环境中提供 `VISION_TOKEN`。

```sh
export VISION_URL='https://example.com/v1/chat/completions'
export VISION_MODEL='your-vision-model'
export MVA_ALLOW_SCREEN=1
"$MVA" "帮我看看流式输出是否流畅，是否持续居底"
```

也可以只运行 `"$MVA"`，在提示后输入目标。任务原文会先发给模型，由模型选择单次操作或持续观察、平台和观察时长。持续观察支持 2 到 300 秒，可直接说「观察 20 秒」。看到「已开始观察」再手动触发回复。观察中可在同一终端继续输入「刚才好像跳了一下，帮我回看一下」。追问只回看最近最多 5 秒的抽样画面，最多选 6 帧，不能回放完整录像或控制设备。主观察未确认而回看发现异常时会提示复核。

- **设备**　自动发现可用的 [USB iPhone](#iphone-真机)、iOS 模拟器和 Android 设备。可直接说「在 iPhone 真机上观察回复」或「在 iOS 模拟器上打开详情」。设置过 `DEVICE` 时，执行 `unset DEVICE` 恢复自动选择。独立视频源 `MVA_STREAM_URL` 只读，不能同时指定设备或应用。
- **画面**　`MVA_ALLOW_SCREEN=1` 允许将定位用的整屏发给模型，定位成功后仅发送选区。观察中选区固定，切换应用可能暴露其他内容。要限制首次上传范围，请用[手动选区](#持续观察)。`MVA_EVIDENCE=1` 允许在本地保存入选画面，报告中可放大查看。默认不落盘保存图片。
- **操作**　默认不点击。另设 `MVA_ALLOW_UI=1` 和 `MVA_ALLOW_ACTIONS=1` 才允许共享过滤后的控件并在当前应用内导航。可以说「打开详情并读取状态」。观察任务若需要先到达指定页面，程序会在导航后重新定位。iPhone 真机操作会前置 `APP` 指定的应用。其他设备可设置 `APP` 校验前台包名。不要用真实敏感数据测试。
- **输出**　默认输出中文结果和 HTML 报告路径。脚本用 `"$MVA" ask --json "你的目标"`。一次性授权可用 `ask --allow-screen`、`--allow-ui`、`--allow-actions`、`--evidence`，环境变量授权持续到取消为止。

## 自然语言任务

默认的本地模式按你指定的步骤执行，不会自行推断路径。**只想说目标，让 AI 自己决定点哪里？** 根据你已有的工具选择下面一种方式。

| 我想做什么 | 选择 | 需要什么 |
| --- | --- | --- |
| 按已知步骤点击、读取、返回 | 默认 `local` | 有限的中文指令和控件全名，无需模型 |
| 让当前对话里的 AI 看控件、选下一步 | `--planner host --allow-ui` | 能持续读写命令行进程的助手 |
| 在终端直接给模型一个目标 | `--planner model --allow-ui` | 兼容 Chat Completions 的模型服务 |
| 每次都跑相同操作并检查闪回 | [固定用例](#端到端测试) | `--case` 加用例文件，无需模型 |

**用已有助手。** 把下面这段发给助手。助手通过标准输入输出回答每一轮。单独在终端运行 `host` 命令会一直等到收到回复或超时。

> 请用 Mobile Visual Agent 的 host 模式，在设置首页开始，帮我找出「键盘」入口在哪一页，读出页标题，再回到首页。允许你读取当前候选控件和操作历史，每轮只选一个动作，最后用 `--expect 通用` 检查结果。

**用模型服务。** 先在环境中配置 `VISION_URL`（完整的 HTTPS 接口地址，例如 `https://example.com/v1/chat/completions`，请替换为真实地址）和 `VISION_MODEL`。需要密钥时通过环境变量 `VISION_TOKEN` 提供。只有本机回环地址允许 HTTP。

```sh
mva_run --app com.apple.Preferences --planner model --allow-ui \
  --task '找到键盘选项所在的页面，读出页面标题，再回到设置首页' \
  --expect 通用
```

`--allow-ui` 允许将任务、候选控件、选中状态和操作历史交给助手或模型。只有在 `model` 模式下额外加 `--allow-screen` 才会发送整屏截图，需要支持图片的模型。请使用授权的测试数据和可信服务。

等待 AI 回复时，运行器会监测候选区域。只要采到目标变化，即使后来恢复原样，也会拒绝过期点击。每项任务最多 16 轮，单轮决策上限 45 秒，整体上限 120 秒。更多指令和宿主协议见[任务指南](TASKS.md)。

## 持续观察

打开待测页面。安装 FFmpeg，按[自然语言任务](#自然语言任务)设置 `VISION_URL`、`VISION_MODEL` 和所需的 `VISION_TOKEN`。接口要兼容 Chat Completions，支持一轮输入多张 PNG。只观察当前屏幕，不打开应用、不读控件树、不点击。看到终端打印 `Observing` 后，在手机上手动触发一段长回复。

```sh
"$MVA" observe --live --seconds 30 --allow-screen \
  --task '检查流式回复是否连续、是否一直跟随最新内容，有没有突然反向跳动'
```

- 已有本机视频源时，把 `--live` 换成 `--stream-url http://127.0.0.1:9100/` 或本机裸 H.264 的 TCP 地址。这条路径只需 Rust 程序和 FFmpeg。视频源由你指定，程序不会校验它属于哪个应用或设备。
- `--allow-screen` 授权向指定服务发送任务、轨迹和选中的画面。默认整屏，包括切换应用后出现的内容。可加 `--region 0,0.12,1,0.72` 限制分析和上传范围。四个数依次为归一化的左、上、宽、高。请按实际消息列表调整，排除标题栏和输入框。仅加 `--evidence` 才将所选图片保存在报告目录。
- 观察时间为 2 到 300 秒，默认 30 秒。首次基线约 1 秒，普通变化约 2 秒一轮。检测到闪回、反向运动、大幅位移或停顿后恢复时可立即送检。连续触发时相邻自动请求至少间隔 250 ms，尾窗除外。每轮最多 6 张图和 16 段轨迹。同一时间只发一个请求，等待期间继续分析，将变化合并到下一轮。采集结束后可能还需等待当前和最后一轮推理，每次请求最长 45 秒。
- 终端的 `summary.findings` 列出模型判定的时间区间和现象，如 `stall` 停顿、`detached` 脱离底部、`jump` 跳动、`flicker` 闪烁。每轮只报最明确的一项。打开 `file` 指向的 JSON，按 `windows[].result` 的帧号查看 `samples` 和已保存的图片。
- `dy` 是估算的垂直位移，正值向下。`bottomGapPx` 是选区底边到最低可辨边缘的距离，单位为解码后的像素。两者都可能为空。`resumedAfterMs` 记录至少 500 毫秒后重新出现变化的间隔。它们只能提示可见异常，不能直接证明列表的真实滚动位置、渲染掉帧或网络卡顿。
- 没有可确认的活动、采样间隔超过 250 毫秒、候选事件未完整入选或模型不确定时会给出 `review`。已判定的异常优先记为 `fail`。断流、模型回复不合规或引用了未发送的帧会报 `error`。短暂变化仍可能因采样或选帧遗漏。

## 观察报告

观察结束后用浏览器打开 `report.html`。点击重点片段、曲线或时间轴定位到对应时刻，点「查看原图」放大最近的关键帧。报告可离线单独打开。`ask --json` 和 `observe` 输出的 `html` 指向网页，`file` 保留原始 JSON 路径。

默认只保存指标和判定。需要影像时，可在配置好模型后运行下面的命令。

```sh
"$MVA" ask --allow-screen --evidence --video "观察 20 秒，检查流式回复是否连续居底"
```

- `--evidence` 或 `MVA_EVIDENCE=1` 保存入选的 PNG，`--video` 或 `MVA_VIDEO=1` 保存无声 MP4。环境变量只作用于一句话入口。`observe` 需要显式传对应参数。
- 录像需要支持 libx264 的 FFmpeg。只录定位完成后的观察选区，未指定选区的 `observe` 默认整屏。按解码到达时间重采样为 30 fps，极短变化请结合原始采样指标和关键帧判断。
- 截图和录像同时保存在本次运行目录并嵌入 HTML。长录像会增加文件体积，分享前请检查敏感信息。删除本地图片不会删除网页中已嵌入的副本。

## 运行测试集

下载 [Excel 模板](../examples/suite.xlsx)，也可以用 [CSV](../examples/suite.csv) 或 [Markdown 表格](../examples/suite.md)。一行一条用例。前三列必填，视觉检查和恢复步骤可省略。模板从简体中文 iOS「设置」首页开始。

| 用例编号 | 测试目标 | 预期结果 | 视觉检查 | 恢复步骤 |
| --- | --- | --- | --- | --- |
| TC001 | 打开通用 | 显示关于本机 | 无回退 |  |
| TC002 | 打开通用，进入关于本机，读取 iOS 版本 | BackButton | 无异常弹窗 | 返回两次 |
| TC003 | 确认通用 | 通用 | 无 |  |

在项目根目录运行。第一条命令只检查整份表格，不连接设备。第二条命令用上面选好的设备执行，运行前请将目标应用置于起始页。

```sh
./target/release/mobile-visual-agent test examples/suite.xlsx --check
./target/release/mobile-visual-agent test examples/suite.xlsx \
  --app com.apple.Preferences --evidence
```

- **接入设备**　默认使用 Argent 截图。加 `--live` 使用本地 Argent 视频流。T3 用户应加 `--device "$DEVICE" --panel "$PANEL"`，需要视频时再加 `--stream-url`。也可以导出环境变量 `DEVICE` 和 `APP`，省略同名参数。
- **填写目标**　默认识别「打开」「点击」「读取」「确认」「返回」等本地指令。自由描述的任务请先配置[模型](#自然语言任务)，检查和执行时都加 `--planner model`，执行时再加 `--allow-ui`。仅在允许发送整屏时加 `--allow-screen`。
- **填写预期**　填可见文字、控件 ID、`显示关于本机` 或 `浏览处于选中状态`。运行器在最后一步独立匹配控件。表头也支持 `id,task,expect,visual,reset`。Excel 只读取第一个工作表，CSV 使用 UTF-8，Markdown 每行两端保留竖线。
- **视觉检查**　`无回退`、`无闪烁`、`无选中态回退` 均检查各次点击后目标区域是否短暂恢复原样，不能识别所有闪烁。`无白屏` 检查整帧至少 98% 像素的 RGB 各通道是否都达到 245，浅色页面可能误报。以上两类检查缺少有效样本会标记 `review`。`无异常弹窗` 依赖读取控件树时驱动报告的弹窗。填 `无` 或留空可关闭额外视觉检查。
- **组合检查**　例如任务填「点击翻译，观察body变化」，视觉检查填「无白屏」。正文和整屏共用同一批帧。若填「无回退」，同时检查点击区域。报告在步骤详情和 `process.checks` 中分别列出结果，失败优先于需复核，全部通过才通过。
- **恢复起始页**　整套用例共用一台设备和一条可选视频流。每行执行后比对起始页的可见控件列表及选中状态，已匹配则不操作。否则执行表内本地恢复指令，留空时最多自动返回 8 次。每行限时 120 秒，恢复限时 60 秒。此检查不回滚应用数据，动态内容变化也可能使恢复失败。
- **查看结果**　普通断言失败后恢复成功会继续下一行。恢复失败、回执不明或设备通道出错时停止，后续行标记 `skipped`。终端输出汇总和 `report.html`、`report.json` 路径。加 `--evidence` 才保存视觉失败样本的目标裁片。报告包含用例编号，避免在编号中写入敏感数据。

## 端到端测试

想在每次发版前重复验收同一个流程，可以用 `--case`。先打开「设置」首页，执行下面的命令。**本次只检查导航和画面变化，不读取版本号。**

```sh
mva_run --case examples/settings.ios.json
```

| 随附用例 | 从哪里开始 | 自动验收什么 |
| --- | --- | --- |
| [设置](../examples/settings.ios.json) | 设置首页，「通用」可见 | 打开「通用」，确认「关于本机」和返回按钮可见，再返回首页 |
| [文件](../examples/files.ios.json) | 中文「文件」应用，「最近项目」已选中 | 切到「浏览」，再切回来，两次都检查有没有闪回 |

要试第二个例子，先手动打开「文件」，再执行 `mva_run --case examples/files.ios.json`。如果使用面板，请先在同一绑定会话里打开目标应用。

**换成自己的应用**时，先打开目标页面，把 `APP` 设为它的 bundle ID 或包名。用 `mva_run --mode inspect --app "$APP"` 读取控件 ID，再按[自定义用例示例](REFERENCE.zh-CN.md#接入自己的应用)编写步骤。Argent 支持单应用内的长按、滑动、滚动、输入和[联动检查](../examples/linked-content.json)。

## 实时陪看

先安装 FFmpeg，连接 Argent。第一条命令适用于简体中文「设置」首页，第二条需要把 `APP` 和指令换成自己的应用和目标。

```sh
./target/release/mobile-visual-agent run --companion --case examples/settings.ios.json
./target/release/mobile-visual-agent run --companion --app "$APP" --task '点击设置，确认通用'
```

要边切直播间边回看，先配置模型、把测试 App 打开到直播间，并将 `APP` 设为包名。以下命令会把当前控件和整屏画面发给已配置的模型。

```sh
./target/release/mobile-visual-agent run --companion --app "$APP" \
  --planner model --allow-ui --allow-screen --task '依次切换三次直播间，每次读取房间标题'
```

打开终端输出的 **Companion** 链接，确认设备后点「开始运行」。页面只监听本机回环地址，链接含临时控制密钥，请勿分享。预览通过鉴权长连接推送缩略图，约每 33 ms 检查一次最新画面。预览跟不上时跳过旧图，运行器的逐帧分析独立进行。仅打开预览不会向模型发送画面。

- **看动作**　绿框是动作目标，蓝色虚框是观察区域。返回、标签切换和滑动直接复核，其余普通动作预告 750 毫秒。输入及命中风险规则的动作须点「仅批准这一次」。批准不会绕过禁止操作或最终复核。目标像素发生过变化时会标红，即使画面已经恢复。
- **接管**　按空格暂停或继续，按 Esc 暂停。直接在手机上操作。暂停期间视频继续，已发出的动作无法撤回，运行超时照常计时。继续时旧目标仍需通过复核。点击「结束任务」取消，关闭网页不会取消任务。
- **临时任务**　运行本地或模型规划的 `--task` 时，可以先暂停，再执行一次临时任务。本地模式使用[中文指令](TASKS.md)，模型模式使用自然语言，模型能看到挂起的目标和已完成步骤。成功后点击「继续原任务」，程序重新读取当前页面，从未完成的步骤继续。不会退回原页面或重复打开应用。临时任务不支持嵌套，失败或需要复核时本次运行结束。
- **替换计划**　用[本地指令](TASKS.md)放弃后续计划，成功后原任务标为 `review / operator_redirect`。固定用例和 host 模式仅支持这种插话方式。
- **操作中回看**　模型任务授权 `--allow-screen` 后，「回看」会暂停操作，将问题和最近 5 秒最多 6 张整屏抽样图发给模型。等回答后手动继续。接管期间画面仍在采集，请避免切入私人页面。
- **异常送检**　同样需要模型任务和整屏授权。默认关闭。开启后仅遇到异常候选才额外发送整屏选帧，与动作规划并行。报告中的 `sessionWindows` 和 `replays` 分别记录送检与回看。发现异常时，原本通过的任务转为复核。会话到任务结束为止，暂停不会延长总时限。
- **纯观察**　`ask --companion` 和 `observe --live --companion` 沿用原有模型授权。观察开始后可以追问最近 5 秒的画面，问题和选区帧发给已配置的模型。此时可结束观察，不能从页面下发手机动作。画面静止时也可立即请求回看。最近五秒不足两帧时会提示样本不足。

`run` 和 `ask` 的陪看默认使用实时流，也可以按命令支持范围指定 `--stream-url`。仅支持前台会话，不支持后台提交、T3 面板或批量测试。任务结束后本机链接失效，结果以终端和 HTML 报告为准。

## 实时视频流

已按上面步骤配置本地 Argent 并安装 FFmpeg 后，打开简体中文「设置」首页，运行以下任一命令。先用 `ffmpeg -version` 确认终端能找到解码器。

```sh
mva_run --live --case examples/settings.ios.json
mva_run --live --app com.apple.Preferences --task '打开通用，返回' --expect 通用
```

`--live` 在 iPhone 真机上读取 USB 画面，在模拟器和 Android 上按设备 ID 查找 Argent 预览流。使用 T3 面板或已有独立视频通道时，改用 [`--stream-url`](REFERENCE.zh-CN.md#取帧与录像) 接入同一设备的 MJPEG 或 H.264。省略两个参数时沿用截图。指定流后，断流会报错并停止派发新动作。

运行器持续解码，在本地保留最近 8 帧。推理期间逐帧检查候选控件，目标即使只闪变一帧又恢复，也会拒绝旧点击。模型按决策轮次接收已授权的信息。点击发出后，观察任务可以在设备回执到达前记录画面变化。

**一次实际运行的输出**来自[本机回环测试](../test/live.test.mjs)，输入是合成 MJPEG。测试把点击回执延迟 900 毫秒，画面在第 17 帧回退，第 18 帧恢复。最终控件正确，运行器仍判定失败。时间从本机收到首帧起算。

```json
{"stream":{"buffered":8,"capacity":8,"error":null,"frames":60,"keyframes":4,"latestKeyframe":18,
"recentKeyframes":[{"ms":0,"seq":1},{"ms":612,"seq":12},{"ms":892,"seq":17},{"ms":948,"seq":18}],
"source":"mpjpeg"},"monitored":8,"verdict":"visual_reverted"}
```

## 视觉检查

固定用例中的点击可加 `"watch": true`。运行器逐帧裁出原目标区域，从首次出现最终样式开始检查两秒。`--task` 可在动作后写「观察body变化」，独立跟踪标识为 body 的正文，详见[任务指南](TASKS.md)。

- **失败**　采样中出现原来的样式，或控件断言失败。
- **需复核**　画面变化不明确、采样覆盖不足，或取图间隔、解码交付间隔、解码延迟超过 250 毫秒。
- **通过**　控件断言成立，采样覆盖完整窗口，且未检测到回退。

每步用于回退判定的历史裁片共享 64 MiB 像素预算。连续相同的裁片只存一份，采样时间逐帧保留。预算不足导致判定窗口缺帧时返回 `review / frame_budget_exceeded`，已检出的回退和白屏仍判失败。该预算只限制历史裁片，进程还需额外内存用于解码、当前画面和报告。

在 Rust 版的[模拟器实测](VERIFICATION.md)中，每个受观察的步骤在两秒内采到 17～20 帧。两次采样之间的短暂变化可能漏检。持续动画、遮挡和布局移动也可能让结果难以判定。

## 报告与持续集成

每次设备运行都会生成 `.runs/<id>/report.json`。在 CI 中可根据退出码判断结果。

| 退出码 | 状态 | 含义 |
| --- | --- | --- |
| 0 | `pass` | 检查通过。 |
| 1 | `fail` | 断言失败或检测到画面回退。 |
| 2 | `review` | 证据不足，验收前需要复核对应步骤。 |
| 3 | `error` | 执行异常，请检查失败原因和设备状态。 |
| 4 | `stopped` | 收到停止请求。 |

密钥请放在环境变量中。控件文字、读取值、局部截图和整屏都可能包含隐私信息。报告的结构化字段不写入任务原文和读取值，已授权的图像或录像可能包含这些内容。固定用例加 `--evidence` 才会保存采样裁片。设备工具和模型服务各自有独立的数据留存策略。

## 常见问题

| 现象 | 先做什么 |
| --- | --- |
| 找不到 `mva_run` 或提示命令不存在 | 回到仓库根目录，在当前终端重新设置 `MVA` 和第 2 步的函数。新终端不会继承它们。 |
| `ambiguous_device` | 多台设备匹配。非交互模式、`ask --json` 和宿主规划模式不会等待选择，请指定 `--device` 或 `DEVICE`。 |
| `device_busy` | 本地运行器已锁定该设备。先检查后台任务和对应的运行报告。 |
| `DEVICE_IN_USE` | 其他 Argent 会话仍占用设备。请在原会话释放或改用另一台设备。 |
| `device_unavailable` 或 `wrong_device` | 核对运行中的 UDID。面板路径与设备 ID 必须来自同一次绑定。 |
| 探测成功却提示 `unsupported_device` | 打开探测报告，确认 `capabilities.automation` 为 `true`。能枚举到设备并不代表能执行任务。 |
| `wrong_foreground` 或 `target_not_found` | 确认应用、页面起点和语言。可在可信终端执行 `mva_run --mode inspect --app com.apple.Preferences --labels` 查看实际名称。 |
| `unsupported_local_command` | 本地模式需要写明操作顺序。只有目标描述时，请改用 `host` 或 `model`。 |
| `stale_target` 或回执为 `unknown` | 先看设备当前状态。前者表示目标已变化，后者表示动作可能已经执行。不要直接重复点击。 |

CLI 退出时会用原会话释放指定设备。`report.json` 中的 `localLockReleased` 表示本地锁已删除。`argentRelease` 分别记录已释放（`released`）、本会话未持锁（`not_held`）、未调用占用设备的工具（`not_used`）或清理失败（`failed`）。清理失败时 `released` 为 `false`，请查看 `cleanupError` 和任务的 `reason`。

## 设备支持

| 平台 | 当前验证范围 |
| --- | --- |
| iOS 模拟器 | Rust Release 版在 iPhone 17 Pro 模拟器、iOS 26.5 简体中文环境下，通过 T3 Device 面板跑通了「设置」「文件」用例和本地中文读取系统版本任务。 |
| Android | Android 真机已验证 Argent 视频流、本地条件点击、长按、收起菜单和返回。设备标识填 Android serial。 |
| iPhone 真机 | 已接入 USB 取流、控件检查、自然语言操作、固定用例和测试集。已在 USB 真机上验证自动发现、按编号选择和探测。取流与操作仅通过回环测试。 |
| 鸿蒙 | 可探测，暂未开放自然语言任务和固定用例执行。 |

### iPhone 真机

用 USB 连接 Mac，解锁手机并信任电脑。安装 Xcode、FFmpeg，按[一句话启动](#一句话启动)配置模型。只有一台可用设备时会直接连接。多台设备时选择「iPhone 真机」。暂不支持 iPad 和无线连接。

**只读观察**　手动打开目标聊天页，确保没有设置 `APP`、`MVA_STREAM_URL` 或操作授权。首次使用会按需编译 Argent 自带的采集工具，macOS 可能要求授予相机权限。下例允许向已配置的模型发送整屏定位图及后续选区。看到「已开始观察」后再触发回复。

```sh
"$MVA" ask --allow-screen "观察 20 秒，检查流式回复是否流畅、是否持续居底"
```

**读取和操作控件**　按 [Argent 真机指南](https://docs.swmansion.com/argent/docs/features/physical-ios-devices/) 在 Xcode 登录 Apple ID，开启 iPhone 开发者模式，首次按提示信任签名的 Runner。下例会打开或前置设置应用。第二条命令要求当前页可见「通用」。

```sh
"$MVA" run --app com.apple.Preferences --mode inspect --labels
"$MVA" run --app com.apple.Preferences --task "打开通用" --live
```

**服务与签名**　CLI 保留 `ARGENT_TOOLS_URL`、`argent link` 和云端配置。默认复用通过 `argent server start` 手动启动的本机回环服务，认证信息随服务读取。若有多个常驻服务，CLI 返回 `ambiguous_argent_server`，请用 `ARGENT_TOOLS_URL` 和对应的 `ARGENT_AUTH_TOKEN` 指定一个。

没有常驻服务时，项目自带的 Argent 可自动启动。在多签名团队的 Mac 上，可在 `~/.argent/mobile-visual-agent.env` 写一行 `ARGENT_IOS_TEAM_ID=你的十位团队ID`。只读取这一项，终端环境变量优先。设置了 `ARGENT_HOME_DIR` 时将文件放在该目录。已运行的服务不会重新加载签名环境。若需更换团队，等任务结束后，用启动该服务的 Argent 安装执行 `argent server stop`，再带上正确的 `ARGENT_IOS_TEAM_ID` 启动。

自然语言导航需要 `--app <bundle-id> --allow-ui --allow-actions`。测试集沿用 `test ... --app <bundle-id> --live`。先用 `inspect` 核对真机控件名和 ID。Argent 0.38.0 的真机接口提供格式化的 XCTest 快照，无法保证与模拟器的控件和弹窗信息完全一致。

取流工具按设备名识别屏幕。同名手机请先重命名或断开其他设备。页面静止时可能没有新帧，运行器保留实际采样间隔，画面不足时给出 `review`。固定用例的 `--live` 和 `--video` 不能同时占用真机采集通道。持续观察可用 `MVA_VIDEO=1` 从同一视频流保存选区录像。

[验证记录](VERIFICATION.md)区分了模拟器实测和本地回环测试。Argent 客户端、宿主和模型协议已通过本地测试。真机取流和操作、真实远程模型推理、云设备和其他系统语言尚未实测。

## 继续使用

[接入自己的应用](REFERENCE.zh-CN.md#接入自己的应用) · [取帧与录像](REFERENCE.zh-CN.md#取帧与录像) · [后台任务与多设备](REFERENCE.zh-CN.md#后台任务与多设备) · [Node.js 接入](REFERENCE.zh-CN.md#nodejs-接入) · [运行器与设备驱动](REFERENCE.zh-CN.md#运行器与设备驱动)
