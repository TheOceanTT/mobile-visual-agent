# Mobile Visual Agent

[English](README.md) · **简体中文**

在电脑上输入一句话，让测试手机点击控件、读取文字、返回上一页。想反复检查同一个流程，也可以运行固定用例，捕捉「最后看起来正常，中间却闪回了一下」的问题。无需修改被测应用。

[跟着做一次](#快速开始) · [让 AI 自己找路](#自然语言任务) · [实时视频流](#实时视频流) · [运行测试集](#运行测试集) · [跑回归测试](#端到端测试) · [排查问题](#常见问题) · [支持哪些设备](#设备支持)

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

**没有设备也能试。** 安装带 libx264 的 FFmpeg，执行 `node --test test/cli.test.mjs`。测试通过本地 HTTP 和 TCP 服务把编码视频送入 Rust 运行器，模拟设备控件和模型回复，无需模型密钥。未安装 FFmpeg 时流测试会显示跳过。

### 2. 选一台设备

在 Mac 上打开 Simulator，启动一台简体中文 iPhone 模拟器。打开「设置」首页，确认看得到「通用」。接下来按所用环境 **二选一**。

**普通终端用 Argent。** 安装依赖时已经带上了 Argent 客户端。执行下面的命令，在结果中找到已启动的 iOS 模拟器，复制它的 `udid`。找不到设备时先核对 [Argent 环境要求](https://docs.swmansion.com/argent/docs/fundamentals/installation/)。

```sh
./node_modules/.bin/argent run list-devices --json
```

将下方占位符换成刚才的 UDID。`mva_run` 是本页定义的终端函数，后面每次操作都使用这台设备。

```sh
DEVICE='替换为模拟器的 UDID'
mva_run() {
  "$MVA" run --device "$DEVICE" "$@"
}
```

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

## 运行测试集

下载 [Excel 模板](examples/suite.xlsx)，也可以用 [CSV](examples/suite.csv) 或 [Markdown 表格](examples/suite.md)。一行一条用例。前三列必填，视觉检查和恢复步骤可省略。模板从简体中文 iOS「设置」首页开始。

| 用例编号 | 测试目标 | 预期结果 | 视觉检查 | 恢复步骤 |
| --- | --- | --- | --- | --- |
| TC001 | 打开通用 | 显示关于本机 | 无回退 |  |
| TC002 | 打开通用，进入关于本机，读取 iOS 版本 | BackButton | 无异常弹窗 | 返回两次 |
| TC003 | 确认通用 | 通用 | 无 |  |

在项目根目录运行。第一条命令只检查整份表格，不连接设备。第二条命令用上面选好的设备执行，运行前请将目标应用置于起始页。

```sh
./target/release/mobile-visual-agent test examples/suite.xlsx --check
./target/release/mobile-visual-agent test examples/suite.xlsx \
  --device "$DEVICE" --app com.apple.Preferences --evidence
```

- **接入设备**　默认使用 Argent 截图。加 `--live` 使用本地 Argent 视频流。T3 用户应加 `--panel "$PANEL"`，需要视频时再加 `--stream-url`。也可以导出环境变量 `DEVICE` 和 `APP`，省略同名参数。
- **填写目标**　默认识别「打开」「点击」「读取」「确认」「返回」等本地指令。自由描述的任务请先配置[模型](#自然语言任务)，检查和执行时都加 `--planner model`，执行时再加 `--allow-ui`。仅在允许发送整屏时加 `--allow-screen`。
- **填写预期**　填可见文字、控件 ID、`显示关于本机` 或 `浏览处于选中状态`。运行器在最后一步独立匹配控件。表头也支持 `id,task,expect,visual,reset`。Excel 只读取第一个工作表，CSV 使用 UTF-8，Markdown 每行两端保留竖线。
- **视觉检查**　`无回退`、`无闪烁`、`无选中态回退` 均检查各次点击后目标区域是否短暂恢复原样，不能识别所有闪烁。`无白屏` 检查整帧至少 98% 像素的 RGB 各通道是否都达到 245，浅色页面可能误报。以上两类检查缺少有效样本会标记 `review`。`无异常弹窗` 依赖读取控件树时驱动报告的弹窗。填 `无` 或留空可关闭额外视觉检查。
- **恢复起始页**　整套用例共用一台设备和一条可选视频流。每行执行后比对起始页的可见控件列表及选中状态，已匹配则不操作。否则执行表内本地恢复指令，留空时最多自动返回 8 次。每行限时 120 秒，恢复限时 60 秒。此检查不回滚应用数据，动态内容变化也可能使恢复失败。
- **查看结果**　普通断言失败后恢复成功会继续下一行。恢复失败、回执不明或设备通道出错时停止，后续行标记 `skipped`。终端输出汇总和 `report.html`、`report.json` 路径。加 `--evidence` 才保存视觉失败样本的目标裁片。报告包含用例编号，避免在编号中写入敏感数据。

## 端到端测试

想在每次发版前重复验收同一个流程，可以用 `--case`。先打开「设置」首页，执行下面的命令。**本次只检查导航和画面变化，不读取版本号。**

```sh
mva_run --case examples/settings.ios.json
```

| 随附用例 | 从哪里开始 | 自动验收什么 |
| --- | --- | --- |
| [设置](examples/settings.ios.json) | 设置首页，「通用」可见 | 打开「通用」，确认「关于本机」和返回按钮可见，再返回首页 |
| [文件](examples/files.ios.json) | 中文「文件」应用，「最近项目」已选中 | 切到「浏览」，再切回来，两次都检查有没有闪回 |

要试第二个例子，先手动打开「文件」，再执行 `mva_run --case examples/files.ios.json`。如果使用面板，请先在同一绑定会话里打开目标应用。

**换成自己的应用**时，先打开目标页面，把 `APP` 设为它的 bundle ID 或包名。用 `mva_run --mode inspect --app "$APP"` 读取控件 ID，再按[自定义用例示例](docs/REFERENCE.zh-CN.md#接入自己的应用)编写步骤。当前支持单应用内可识别控件的点击和断言，暂不支持滑动、输入文字或跨应用流程。

## 实时视频流

已按上面步骤配置本地 Argent 并安装 FFmpeg 后，打开简体中文「设置」首页，运行以下任一命令。先用 `ffmpeg -version` 确认终端能找到解码器。

```sh
mva_run --live --case examples/settings.ios.json
mva_run --live --app com.apple.Preferences --task '打开通用，返回' --expect 通用
```

`--live` 按设备 ID 查找 Argent 预览流。使用 T3 面板或已有独立视频通道时，改用 [`--stream-url`](docs/REFERENCE.zh-CN.md#取帧与录像) 接入同一设备的 MJPEG 或 H.264。省略两个参数时沿用截图。指定流后，断流会报错并停止派发新动作。

运行器持续解码，在本地保留最近 8 帧。推理期间逐帧检查候选控件，目标即使只闪变一帧又恢复，也会拒绝旧点击。模型按决策轮次接收已授权的信息。点击发出后，观察任务可以在设备回执到达前记录画面变化。

**一次实际运行的输出**来自[本机回环测试](test/cli.test.mjs)，输入是合成 MJPEG。测试把点击回执延迟 900 毫秒，画面在第 17 帧回退，第 18 帧恢复。最终控件正确，运行器仍判定失败。时间从本机收到首帧起算。

```json
{"stream":{"buffered":8,"capacity":8,"error":null,"frames":60,"keyframes":4,"latestKeyframe":18,
"recentKeyframes":[{"ms":0,"seq":1},{"ms":612,"seq":12},{"ms":892,"seq":17},{"ms":948,"seq":18}],
"source":"mpjpeg"},"monitored":8,"verdict":"visual_reverted"}
```

## 视觉检查

固定用例中的点击可加 `"watch": true`。运行器逐帧裁出原目标区域，从首次出现最终样式开始检查两秒。普通 `--task` 会在点击前复核目标，不执行这项点击后断言。

- **失败**　采样中出现原来的样式，或控件断言失败。
- **需复核**　画面变化不明确、采样覆盖不足，或取图间隔、解码交付间隔、解码延迟超过 250 毫秒。
- **通过**　控件断言成立，采样覆盖完整窗口，且未检测到回退。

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

密钥请放在环境变量中。控件文字、读取值、局部截图和整屏都可能包含隐私信息。任务报告不写入任务原文、读取值和整屏。固定用例加 `--evidence` 才会保存采样裁片。设备工具和模型服务各自有独立的数据留存策略。

## 常见问题

| 现象 | 先做什么 |
| --- | --- |
| 找不到 `mva_run` 或提示命令不存在 | 回到仓库根目录，在当前终端重新设置 `MVA`、`DEVICE` 和第 2 步的函数。新终端不会继承它们。 |
| `device_unavailable` 或 `wrong_device` | 核对运行中的 UDID。面板路径与设备 ID 必须来自同一次绑定。 |
| 探测成功却提示 `unsupported_device` | 打开探测报告，确认 `capabilities.automation` 为 `true`。能枚举到设备并不代表能执行任务。 |
| `wrong_foreground` 或 `target_not_found` | 确认应用、页面起点和语言。可在可信终端执行 `mva_run --mode inspect --app com.apple.Preferences --labels` 查看实际名称。 |
| `unsupported_local_command` | 本地模式需要写明操作顺序。只有目标描述时，请改用 `host` 或 `model`。 |
| `stale_target` 或回执为 `unknown` | 先看设备当前状态。前者表示目标已变化，后者表示动作可能已经执行。不要直接重复点击。 |

## 设备支持

| 平台 | 当前验证范围 |
| --- | --- |
| iOS 模拟器 | Rust Release 版在 iPhone 17 Pro 模拟器、iOS 26.5 简体中文环境下，通过 T3 Device 面板跑通了「设置」「文件」用例和本地中文读取系统版本任务。 |
| Android | Argent 驱动已接入自动化操作，设备标识填 Android serial。尚未连接设备实测。 |
| iOS 真机与鸿蒙 | 默认驱动可以探测 Argent 列出的设备，暂未开放自然语言任务和固定用例执行。 |

[验证记录](VERIFICATION.md)区分了模拟器实测和本地回环测试。Argent 客户端、宿主和模型协议已通过本地测试。真机、Argent 直连设备、真实远程模型推理、云设备和其他系统语言尚未实测。

## 继续使用

[接入自己的应用](docs/REFERENCE.zh-CN.md#接入自己的应用) · [取帧与录像](docs/REFERENCE.zh-CN.md#取帧与录像) · [后台任务与多设备](docs/REFERENCE.zh-CN.md#后台任务与多设备) · [Node.js 接入](docs/REFERENCE.zh-CN.md#nodejs-接入) · [运行器与设备驱动](docs/REFERENCE.zh-CN.md#运行器与设备驱动)

## 许可协议

本项目按 [MIT + NO CLAUDE（MITNC-1.0）](LICENSE) 公开源码。第 2 条排除了 Anthropic 及该条款定义的关联方和系统。[第三方依赖](THIRD_PARTY.md) 沿用各自的许可条款，部分 Argent 二进制文件另有限制。
