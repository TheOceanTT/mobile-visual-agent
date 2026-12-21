![Mobile Visual Agent](docs/images/cover.svg)

<p align="center"><a href="README.md">English</a> · <strong>简体中文</strong></p>

用一句话操作手机，或把界面操作写成可重复执行的端到端测试（E2E）。Rust 运行器在电脑上通过 [Argent](https://github.com/software-mansion/argent) 读取控件、点击和连续截图。被测应用无需改代码，本地中文指令和固定用例也无需模型密钥。

**标签切换后闪回了一下，测试能发现吗？** 在[「文件」用例](examples/files.ios.json)中，运行器点击「浏览」，检查它是否选中，同时观察标签区域两秒。只要采到的画面显示标签又回到了原来的样子，即使最终页面正确，测试也会失败。

[快速开始](#快速开始) · [自然语言任务](#自然语言任务) · [端到端测试](#端到端测试) · [视觉检查](#视觉检查) · [报告与持续集成](#报告与持续集成)

<details>
<summary>Rust 和 Node.js 各自负责什么？</summary>

Rust 负责[命令行和设备锁](src/main.rs)、[自然语言任务](src/task.rs)、[模型与宿主决策](src/planner.rs)、[固定用例](src/scenario.rs)、[视觉分析](src/visual.rs)和[多设备调度](src/matrix.rs)。采样帧在本机解码和比对，模型无需逐帧处理视频。

连接设备时，Rust 通过标准输入输出调用 [Node.js 适配器](src/bridge.mjs)，由它对接 [Argent SDK 和 T3 Device 面板](src/drivers.mjs)。控件树和 PNG 数据在本机进程间传递。设备操作仍需 Node.js。Rust 命令行的帮助、用例校验和 Rust 单元测试无需安装 npm 依赖。

</details>

## 快速开始

先安装 rustup。仓库通过 [rust-toolchain.toml](rust-toolchain.toml) 指定 Rust 1.94.1。以下命令只编译运行器并校验用例，无需连接设备或编译被测应用。

```sh
git clone https://github.com/TheOceanTT/mobile-visual-agent.git
cd mobile-visual-agent
cargo build --release --locked
cargo test --locked
./target/release/mobile-visual-agent validate --case examples/settings.ios.json
./target/release/mobile-visual-agent validate --case examples/files.ios.json
```

两个示例应分别输出 `{"steps":3,"valid":true}`。`validate` 只检查文件格式，选择器是否匹配需要在设备上验证。

执行设备命令或集成测试前，安装 Node.js 24.x（24.15 及以上）和 npm，然后在仓库根目录安装依赖并运行测试。

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm test
```

原来的 `node cli.mjs`、`node matrix.mjs` 和 [Node.js 库](index.mjs) 都调用同一个 Rust Release 程序。更新 Rust 源码后，请重新执行 `cargo build --release --locked`。设备适配器和报告目录以构建时的项目目录为准，请保留源码目录。仅复制可执行文件无法操作设备。

### 第一次连接设备

准备一台已授权的测试设备，提前安装被测应用并按需登录。参照 [Argent 安装指南](https://docs.swmansion.com/argent/docs/fundamentals/installation/) 配置设备环境。以 iOS 模拟器为例，先启动模拟器，打开「设置」首页，确认「通用」可见，再把下面的占位符替换成模拟器的 UDID。

```sh
export DEVICE='your-simulator-udid'
./target/release/mobile-visual-agent run --device "$DEVICE" --mode probe
./target/release/mobile-visual-agent run --device "$DEVICE" --mode inspect --app com.apple.Preferences
./target/release/mobile-visual-agent run --device "$DEVICE" --case examples/settings.ios.json
```

`probe` 检查能否找到设备，执行任务前请查看报告中的 `capabilities.automation`。`inspect` 列出可用的控件标识。最后一条命令进入「通用」，核对「关于本机」入口和返回按钮，再回到设置首页。终端最后一行的 `status` 是执行结果，`file` 是报告路径。

| 平台 | 当前验证范围 |
| --- | --- |
| iOS 模拟器 | Rust Release 版在 iPhone 17 Pro 模拟器、iOS 26.5 简体中文环境下，通过 T3 Device 面板跑通了「设置」「文件」用例和本地中文读取系统版本任务。 |
| Android | Argent 驱动已接入自动化操作，设备标识填 Android serial。尚未连接设备实测。 |
| iOS 真机与鸿蒙 | 默认驱动可以探测 Argent 列出的设备，暂未开放自然语言任务和固定用例执行。 |

[验证记录](VERIFICATION.md)区分了模拟器实测和本地回环测试。Argent 客户端、宿主和模型协议已通过本地测试。真机、Argent 直连设备、真实远程模型推理、云设备和其他系统语言尚未实测。

<details>
<summary>使用 T3 Device 面板（可选）</summary>

先在面板绑定的会话里打开目标应用。把 `PANEL` 设为该会话返回的 `agent-device` 命令绝对路径，设备命令都要带上面板参数。

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --panel "$PANEL" --case examples/settings.ios.json
```

批量取帧需要本地 iOS 模拟器、Runner 截图、批处理能力，以及能在截图写入时实时读取的共享目录。

</details>

## 自然语言任务

临时操作用 `--task`，无需编写 JSON 文件。默认解析器支持一组有限的中文指令。先打开中文版「设置」首页，再执行下面的命令。

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --app com.apple.Preferences --open \
  --task '打开通用，进入关于本机，读取 iOS 版本，返回两次' --expect 通用
```

`--open` 会启动应用，应用可能恢复到上次的页面。`--expect` 独立检查最终页面上是否有完全匹配的文字或控件 ID。读取的值会显示在终端的 `readings` 中。

| 决策方式 | 适用场景 | 传出的数据 |
| --- | --- | --- |
| `local`（默认） | 已知每一步，使用「打开」「读取」「返回」等指令，目标写完整名称或 ID。 | 不请求模型。 |
| `--planner model --allow-ui` | 只描述目标，由兼容 Chat Completions 的模型逐步决策。 | 任务、候选控件、选中状态和操作历史。发送整屏还需 `--allow-screen` 和支持图片的模型。 |
| `--planner host --allow-ui` | 由已有的 AI 助手管理命令行进程。 | 通过标准输出和输入交换观察结果和决策。在普通终端单独运行会等待宿主回复。 |

使用模型时，通过环境变量设置完整的 HTTPS 接口地址 `VISION_URL`、模型名 `VISION_MODEL` 和可选的 `VISION_TOKEN`。仅本机回环地址可用 HTTP。下面的示例让模型自己选择路径，起点是中文版「设置」首页。

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --app com.apple.Preferences \
  --planner model --allow-ui \
  --task '找到键盘选项所在的页面，读出页面标题，再回到设置首页' \
  --expect 通用
```

每轮只能引用当前页面的控件。等待决策时，运行器会采集可点击区域的画面。如果观察到目标发生变化，即使后来恢复原样，运行器也会拒绝这次点击。执行前还会复核前台应用和目标。点击回执不明时不会自动重试。

任务在前台运行，支持导航、读取和等待。每次最多 16 轮，单轮决策上限 45 秒，整体上限 120 秒。需要检查点击后两秒内是否闪回时，请用固定用例。宿主交互协议和 Node.js 调用方式见[任务指南](TASKS.md)。

## 端到端测试

每个固定用例绑定一个应用，按顺序执行断言和点击。运行前先把应用切到指定起点。

| 示例 | 起点 | 验收内容 |
| --- | --- | --- |
| [设置](examples/settings.ios.json) | 设置首页，「通用」可见 | 进入「通用」，确认「关于本机」和返回按钮可见，再返回首页。 |
| [文件](examples/files.ios.json) | 中文界面，「最近项目」已选中 | 切换到「浏览」，再切回「最近项目」，两次都检查是否闪回。 |

### 接入自己的应用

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

## 视觉检查

![两次采样的最终状态相同，第二次在 900 毫秒时出现了一帧旧样式，因此失败](docs/images/watch.svg)

在这个[自动化测试样例](src/visual.rs)中，每个文件夹代表一次采样，间隔 100 毫秒。两行的最后一帧都显示选中。下排第 10 帧（900 毫秒）短暂恢复成空心图标，运行器因此判定失败。

对于开启 `watch` 的点击，运行器会连续截图，把原目标区域与点击前后的外观进行比较。从首次采到符合最终外观的画面开始，观察两秒。

- **失败**　采样中出现原来的样式，或控件断言失败。
- **需复核**　画面变化不明确、采样覆盖不足，或取图间隔、解码交付间隔、解码延迟超过 250 毫秒。
- **通过**　控件断言成立，采样覆盖完整窗口，且未检测到回退。

在 Rust 版的[模拟器实测](VERIFICATION.md)中，每个受观察的步骤在两秒内采到 17～20 帧。两次采样之间的短暂变化可能漏检。持续动画、遮挡和布局移动也可能让结果难以判定。

<details>
<summary>取帧方式、判定阈值与录像复核</summary>

Argent 在点击后连续请求截图。面板将一次点击与 24 次截图放在同一批次，边写入边读取。时间戳取自 SDK 返回或本机文件写入，无法代表设备屏幕刷新时间。点击前后至少要有 2% 的像素不同，任一 RGB 通道差值达到 24 即视为像素变化。这些阈值尚未跨机型标定。

安装 FFmpeg 且驱动支持录制时，可以加 `--video`，通过录像时间戳独立复核开启观察的步骤。任一来源发现回退均判失败。如果只有录像采样存在间隔过大的问题，仍保留完整的在线检查结论。

</details>

## 报告与持续集成

每次运行都会生成 `.runs/<id>/report.json`。在 CI 中可根据退出码判断结果。

| 退出码 | 状态 | 含义 |
| --- | --- | --- |
| 0 | `pass` | 检查通过。 |
| 1 | `fail` | 断言失败或检测到画面回退。 |
| 2 | `review` | 证据不足，验收前需要复核对应步骤。 |
| 3 | `error` | 执行异常，请检查失败原因和设备状态。 |
| 4 | `stopped` | 收到停止请求。 |

密钥请放在环境变量中。控件文字、读取值、局部截图和整屏都可能包含隐私信息。任务报告不写入任务原文、读取值和整屏。固定用例加 `--evidence` 才会保存采样裁片。设备工具和模型服务各自有独立的数据留存策略。

- **后台运行**　固定用例可把 `run` 换成 `submit`。通过 `./target/release/mobile-visual-agent status "$RUN_ID"` 查询，用 `./target/release/mobile-visual-agent stop "$RUN_ID"` 请求停止。停止无法撤销已下发的动作，回执不明时请先检查设备现场。
- **多设备并行**　复制[矩阵模板](matrix.example.json)，替换设备标识，配置各行指定的 HTTPS 地址和令牌环境变量，再执行 `./target/release/mobile-visual-agent matrix "$MATRIX_FILE"`。每行使用独立进程，设备不能重复。模板默认只探测。要运行用例，将 `mode` 改为 `hybrid` 并填写相对启动目录的 `case` 路径。
- **Argent 回放**　`./target/release/mobile-visual-agent run --device "$DEVICE" --mode replay --file "$REVIEWED_FLOW"` 直接交给 Argent 检查并执行已审核的 YAML 流程，不经过 JSON 运行器的检查。

<details>
<summary>作为 Node.js 库接入</summary>

从 [index.mjs](index.mjs) 导入接口。在仓库根目录运行以下 ES 模块前，先设置 `CASE_FILE` 和 `DEVICE`。

```js
import { readFile } from 'node:fs/promises'
import { argent, runScenario } from './index.mjs'

const scenario = JSON.parse(await readFile(process.env.CASE_FILE, 'utf8'))
const driver = argent(process.env.DEVICE)
const result = await runScenario(scenario, { driver })
console.log(result.status)
```

调用方负责设备独占和产物目录。自定义驱动需实现 `tree(signal)`、`capture(signal)` 和 `tap(frame, signal, ref)`，分别提供标准化节点树、PNG 字节和点击确认。矩形的 `x`、`y`、`width`、`height` 使用相对于屏幕宽高的归一化坐标。执行失败时抛出错误。

</details>

## 许可协议

本项目按 [MIT + NO CLAUDE（MITNC-1.0）](LICENSE) 公开源码。第 2 条排除了 Anthropic 及该条款定义的关联方和系统。[第三方依赖](THIRD_PARTY.md) 沿用各自的许可条款，部分 Argent 二进制文件另有限制。
