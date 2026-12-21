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
| `expect` | 每步必填，所有选择器都要在约 8 秒内唯一匹配。至少填写 `id` 或 `label`，可加 `kind` 和 `selected`。所有填写的字段都要匹配。 |
| `tap` | 省略时只做断言。目标不唯一、不可用、位置越界或复核时发生变化，均不会点击。 |
| `watch` | 点击步骤可选。观察点击前目标所在的矩形区域，适合位置稳定且外观有明显变化的控件。 |
| `instruction` | 点击步骤可选。告诉视觉模型这一步的目标，默认使用点击选择器。 |

默认的 `hybrid` 模式在本地检查控件和图像。使用 `--mode agent --allow-crops` 时，视觉模型会收到目标区域截图和操作说明。它只能批准或拒绝这次点击，步骤和验收条件仍由用例决定。

自然语言任务和 JSON 用例都要求在单个应用内有可识别的控件。目前不支持任意坐标、滑动、输入文字或跨应用操作。请先审查要执行的内容，按钮过滤无法阻止所有有副作用的操作。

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
- **多设备并行**　复制[矩阵模板](../matrix.example.json)，替换设备标识，配置各行指定的 HTTPS 地址和令牌环境变量，再执行 `./target/release/mobile-visual-agent matrix "$MATRIX_FILE"`。每行使用独立进程，设备不能重复。模板默认只探测。要运行用例，将 `mode` 改为 `hybrid` 并填写相对启动目录的 `case` 路径。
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

原来的 `node cli.mjs`、`node matrix.mjs` 和 [Node.js 库](../index.mjs) 都调用同一个 Rust Release 程序。更新 Rust 源码后，请重新执行 `cargo build --release --locked`。设备适配器和报告目录以构建时的项目目录为准，请保留源码目录。仅复制可执行文件无法操作设备。

## 运行器与设备驱动

Rust 负责[命令行和设备锁](../src/main.rs)、[自然语言任务](../src/task.rs)、[模型与宿主决策](../src/planner.rs)、[固定用例](../src/scenario.rs)、[视频流与帧缓冲](../src/live.rs)、[视觉分析](../src/visual.rs)和[多设备调度](../src/matrix.rs)。采样帧在本机解码和比对，模型无需逐帧处理视频。

连接设备时，Rust 通过标准输入输出调用 [Node.js 适配器](../src/bridge.mjs)，由它对接 [Argent SDK 和 T3 Device 面板](../src/drivers.mjs)。控件树和 PNG 数据在本机进程间传递。设备操作仍需 Node.js。Rust 命令行的帮助、用例校验和 Rust 单元测试无需安装 npm 依赖。

从仓库根目录运行 `cargo test --locked` 验证 Rust 核心。构建 Release 版本并安装 npm 依赖后，执行 `npm test` 验证命令行、设备适配器和 Node.js 接口。
