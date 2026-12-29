# 使用参考

[回到中文入门指南](../README.zh-CN.md) · [English](REFERENCE.md)

以下命令均从仓库根目录执行。先按入门指南安装依赖，设置 `DEVICE` 和目标应用。T3 面板的设备命令还需加 `--panel "$PANEL"`，YAML 回放仅支持 Argent。

## 接入自己的应用

将 `APP` 设为应用的 bundle ID 或包名。需要查看可见文字时，在可信终端加上 `--labels`。优先使用稳定的 ID，Android 资源 ID 带有包名前缀时要完整保留。

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --mode inspect --app "$APP"
```

把用例保存为 `gallery.json`。下面的 ID 为示例，执行前请换成实际应用和控件的标识。

```json
{
  "version": 1,
  "name": "切换到列表视图",
  "app": "org.example.gallery",
  "steps": [
    { "expect": [{ "id": "gallery.root" }] },
    {
      "tap": { "id": "gallery.list" },
      "instruction": "选择列表视图",
      "watch": true,
      "expect": [{ "id": "gallery.list", "selected": true }]
    }
  ]
}
```

```sh
./target/release/mobile-visual-agent validate --case gallery.json
./target/release/mobile-visual-agent run --device "$DEVICE" --case gallery.json
```

| 字段 | 规则 |
| --- | --- |
| `app` | 必须与前台应用完全一致。出现弹窗或控件树被截断时中止。 |
| `expect` | 每步必填，每个选择器都须匹配。选择器用 `id`、`label` 或 `contains`，可组合 `kind`、`selected`、`within` 和 `nth`。 |
| `tap` / `longPress` | 点击或长按 800 毫秒。每步最多一个动作，省略则只断言。 |
| `watch` | `true` 观察动作原区域。对象形式指定独立观察目标。 |
| `instruction` | 点击步骤可选。告诉视觉模型这一步的目标，默认使用点击选择器。 |

默认的 `hybrid` 模式在本地检查控件和图像。使用 `--mode agent --allow-crops` 时，视觉模型会收到目标区域截图和操作说明。它只能批准或拒绝这次点击，步骤和验收条件仍由用例决定。

固定用例从第 2 步起，在锁定操作目标前给转场最多 1 秒。截图模式要求连续两次目标框和裁片一致。实时流要求目标框稳定且至少 90ms 内区域没有明显变化，静止停发的 iPhone 无需额外帧。目标身份变化、超时或锁定后再次变化会报 `stale_target`，不会重发动作。

### 联动检查

[长按消息并检查正文](../examples/linked-content.json)展示了独立观察和恢复检查。将示例应用、控件 ID 和文案替换为实际值。每个动作还需同级 `expect`。

```json
[
  { "scroll": { "target": { "id": "feed" }, "direction": "down" } },
  { "swipe": { "target": { "id": "card" }, "direction": "left" } },
  { "type": { "target": { "id": "query" }, "text": "Hello" } }
]
```

- `contains` 区分大小写，匹配 label 子串。`within` 以唯一容器的矩形完整包含为准，排除容器自身。`nth` 按控件树顺序从 1 开始。没有指定序号时重名会停止执行。
- `up/down/left/right` 表示手指方向。滑动有惯性，滚动减速停止。输入前先聚焦普通输入框，设备必须能报告焦点。输入不清空、不回车、不发送，禁止密码和密钥占位符。使用测试数据。
- `watch.target` 使用动作前后都可定位的选择器。截图模式在动作后定位一次，相邻正文裁片至少 2% 的像素变化时重新读树并重裁当前帧，结束时再核对两次控件树。视频流模式定期更新位置。两种模式都按初始尺寸缩放比对。控件消失、歧义或终态不稳定会中止。默认要求画面变化，`expect: "restored"` 检查同一选择器首次观察前的画面，`text` 额外精确匹配 label 或 value。文本正确仍需视觉通过。采样不足标记为复核。没有内置翻译质量评分。
- 使用 Argent 默认模式或自然语言任务。T3 面板和固定用例的 `--mode agent` 只执行点击。联动观察支持 `--live` 或截图，不能和 `--video` 同用。加 `--evidence` 保存可能含私密内容的裁片。自定义 Node 驱动需提供 `perform(operation, frame, signal, ref)` 执行新动作。

## 取帧与录像

### 持续取帧

在 `run` 的自然语言任务或固定用例、`submit` 的固定用例上，选择一种方式。下面的命令沿用[使用指南](GUIDE.zh-CN.md#快速开始)里的 `mva_run`。先安装 FFmpeg，确保输入为当前设备的完整屏幕，方向与控件树一致。

```sh
mva_run --live --case examples/settings.ios.json
mva_run --stream-url http://127.0.0.1:9100/ --case examples/settings.ios.json
mva_run --stream-url tcp://127.0.0.1:1234 --app "$APP" --task '打开详情' --expect 详情
```

- **[iPhone 真机](GUIDE.zh-CN.md#iphone-真机)**　使用 Argent 随包提供的 AVFoundation 采集工具和本机 MJPEG。报告中 `stream.onChange` 表示静止时允许不发帧。
- **iOS 模拟器和 Android**　`--live` 在探测设备后读取 `ARGENT_TOOLS_URL` 或本项目安装的 `argent server status --json`。它使用 Argent 0.38.0 的内部预览接口 `/preview/simulator-server/{id}`，校验返回的设备 ID，再连接视频。该接口可能随 Argent 升级变化。不支持与 `--panel` 同用。
- **MJPEG**　HTTP 输入须为连续的 multipart JPEG，例如已启动的 [WebDriverAgent MJPEG 服务](https://github.com/appium/WebDriverAgent/blob/master/WebDriverAgentLib/Utilities/FBMjpegServer.m)。WDA 自己采集 JPEG，运行器只建立一次连接。
- **H.264**　TCP 输入须为裸 Annex B 码流。可按 [scrcpy 独立服务说明](https://github.com/Genymobile/scrcpy/blob/master/doc/develop.md#standalone-server) 启动同版本的服务端，使用 `tunnel_forward=true audio=false control=false raw_stream=true video_codec=h264`，将视频端口转发到本机。每次执行需要可接受新连接的服务。
- **独立流**　`--stream-url` 只接受本机地址，不能带账号、查询参数或片段。运行器不会安装服务、配置端口转发或校验手填视频源的设备身份。设备操作仍由原驱动负责，视频源不扩展设备支持范围。

Rust 按原始到达顺序解码，画面等比缩至宽度最多 640 像素，不插帧。首帧和相对上一关键帧至少 2% 像素变化的帧记为视觉关键帧。候选区单独逐帧对比决策基准，任一像素的 RGB 任一通道差值达到 24，旧点击就失效。动作任务在写入设备通道前再次检查，单台设备一次只允许一个点击等待回执。

报告的 `stream.recentKeyframes` 保留最近 8 个关键帧的序号和相对到达时间，`steps[].monitored` 是推理期间收到的帧数，`steps[].live` 给出观察窗口内的帧序号、时间和局部差异。`steps[].ackSourceSeq` 记录收到点击回执时最新的帧序号。时间取自本机解码端，不能证明上游没有丢帧。只有 `--evidence` 会保存目标裁片。

首帧等待上限为 6 秒，随后连续 1 秒无帧报 `stream_stalled`，静止时停发的源也会触发。断流报 `stream_disconnected`，解码画面尺寸改变报 `stream_geometry_changed`，观察进度落后超过 8 帧报 `stream_buffer_overrun`。不会切换为截图或重发已提交的动作。

### 默认截图与独立录像

Argent 在点击后连续请求截图。面板将一次点击与 24 次截图放在同一批次，边写入边读取。时间戳取自 SDK 返回或本机文件写入，无法代表设备屏幕刷新时间。点击前后至少要有 2% 的像素不同，任一 RGB 通道差值达到 24 即视为像素变化。这些阈值尚未跨机型标定。

安装 FFmpeg 且驱动支持录制时，可以加 `--video`，通过录像时间戳独立复核开启观察的步骤。任一来源发现回退均判失败。如果只有录像采样存在间隔过大的问题，仍保留完整的在线检查结论。

## 后台任务与多设备

- **后台运行**　固定用例可把 `run` 换成 `submit`。通过 `./target/release/mobile-visual-agent status "$RUN_ID"` 查询，用 `./target/release/mobile-visual-agent stop "$RUN_ID"` 请求停止。停止无法撤销已下发的动作，回执不明时请先检查设备现场。
- **多设备并行**　复制[矩阵模板](../examples/matrix.example.json)，替换设备标识，配置各行指定的 HTTPS 地址和令牌环境变量，再执行 `./target/release/mobile-visual-agent matrix "$MATRIX_FILE"`。每行使用独立进程，设备不能重复。模板默认只探测。要运行用例，将 `mode` 改为 `hybrid` 并填写相对启动目录的 `case` 路径。
- **Argent 回放**　`./target/release/mobile-visual-agent run --device "$DEVICE" --mode replay --file "$REVIEWED_FLOW"` 直接交给 Argent 检查并执行已审核的 YAML 流程，不经过 JSON 运行器的检查。

## Node.js 接入

从 [index.mjs](../index.mjs) 导入接口。在仓库根目录运行以下 ES 模块前，先设置 `CASE_FILE` 和 `DEVICE`。

```js
import { readFile } from 'node:fs/promises'
import { argent, runScenario } from './index.mjs'

const scenario = JSON.parse(await readFile(process.env.CASE_FILE, 'utf8'))
const driver = argent(process.env.DEVICE)
const result = await runScenario(scenario, { driver })
console.log(result.status)
```

调用方负责设备独占和产物目录。自定义驱动需实现 `tree(signal)`、`capture(signal)` 和 `tap(frame, signal, ref)`，分别提供标准化节点树、PNG 字节和点击确认。矩形的 `x`、`y`、`width`、`height` 使用相对于屏幕宽高的归一化坐标。执行失败时抛出错误。

原来的 `node cli.mjs`、`node matrix.mjs` 和 [Node.js 库](../index.mjs) 都调用同一个 Rust Release 程序。更新 Rust 源码后，请重新执行 `cargo build --release --locked`。设备适配器和报告目录以构建时的项目目录为准，请保留源码目录。使用 Argent 时还需要 Node.js 适配器。

## 运行器与设备驱动

[原生直连](GUIDE.zh-CN.md#原生直连)将采集和动作交给 [Rust 驱动](../src/native/mod.rs)。[几何快照](../src/native/geometry.rs)将归一化区域映射为 scrcpy 视频坐标或 WDA 屏幕点。[推理接口](../src/vision/inference.rs)只返回候选，[运行器](../src/vision/runtime.rs)执行复核和验收。回放跳过推理接口。

| 职责 | 源码 |
| --- | --- |
| 命令入口与设备锁 | [`main.rs`](../src/main.rs) · [`runner.rs`](../src/runner.rs) |
| 自然语言任务与模型决策 | [`ask.rs`](../src/ask.rs) · [`task/mod.rs`](../src/task/mod.rs) · [`planner.rs`](../src/planner.rs) |
| 固定用例与控件定位 | [`scenario.rs`](../src/scenario.rs) · [`selector.rs`](../src/selector.rs) |
| 动作执行与联动观察 | [`action/mod.rs`](../src/action/mod.rs) · [`action/tracking.rs`](../src/action/tracking.rs) |
| 实时取帧与视觉分析 | [`live.rs`](../src/live.rs) · [`visual.rs`](../src/visual.rs) · [`observe/mod.rs`](../src/observe/mod.rs) |
| 设备选择与通信 | [`device.rs`](../src/device.rs) · [`driver/mod.rs`](../src/driver/mod.rs) · [`driver/bridge.mjs`](../src/driver/bridge.mjs) · [`driver/drivers.mjs`](../src/driver/drivers.mjs) |
| 测试集与多设备调度 | [`suite/mod.rs`](../src/suite/mod.rs) · [`matrix.rs`](../src/matrix.rs) |
| 陪看与公共样式 | [`companion/`](../src/companion/) · [`ui/`](../src/ui/) |
| 单次报告与测试集页面 | [`report/report.html`](../src/report/report.html) · [`suite/report.html`](../src/suite/report.html) |
| 报告与 Node.js 接口 | [`report/mod.rs`](../src/report/mod.rs) · [`library.rs`](../src/library.rs) |

Rust 在本机解码和比对采样帧。使用 Argent 或面板时，Rust 通过标准输入输出与 Node.js 适配器交换控件树、画面和动作，由适配器对接 Argent 或 T3 Device 面板。查看帮助、校验用例和运行 Rust 单元测试无需安装 npm 依赖。

从仓库根目录运行 `cargo test --locked` 验证 Rust 核心。构建 Release 版本并安装 npm 依赖后，执行 `npm test` 验证命令行、设备适配器和 Node.js 接口。
