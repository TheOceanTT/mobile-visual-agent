# Mobile Visual Agent

本项目按 [MIT + NO CLAUDE（MITNC-1.0）](LICENSE) 公开源码。第 2 条排除了 Anthropic 及其指定关联方和系统。第三方依赖沿用[各自的许可条款](THIRD_PARTY.md)。

A Node.js mobile UI automation runtime for natural-language tasks, repeatable scenarios and short visual checks. See [dependencies and licensing](THIRD_PARTY.md).

用一句话驱动测试设备，或者用固定用例执行可重复的界面断言、点击和短时视觉检查。运行器不需要导入被测应用的代码，也不需要给客户端集成 SDK。当前适用于有可识别控件的流程。每个用例绑定一个应用，换应用就换文件。

## [自然语言操作](TASKS.md)

```sh
node cli.mjs run --device "$DEVICE" --app com.apple.Preferences --open \
  --task '打开通用，进入关于本机，读取 iOS 版本，返回两次' --expect 通用
```

默认用本地中文指令。只描述目标时，使用 `--planner model --allow-ui` 连接模型，或由已有 AI 助手使用 `--planner host --allow-ui` 逐步决策。无需 JSON。安装、设备前置条件、数据授权和调用方式见[任务指南](TASKS.md)。

## 固定用例

例如，在「文件」里切到「浏览」，等标签变成选中状态，再检查它有没有短暂跳回去。执行器先读控件树找到目标，确认位置和图像后点击。画面持续采集两秒，最后再读控件树核对结果。中间出现旧画面，即使最终标签正确也会报错。

## 本地试用

设备操作默认通过 Argent，图像处理使用 pngjs。部分上游二进制文件采用专有许可。此仓库只包含项目源码、依赖清单与文档，详情见[第三方依赖](THIRD_PARTY.md)。

建议 Node.js 24.15+ 的 24.x 版本。只运行以下命令不会连接设备。

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm test
node cli.mjs validate --case examples/settings.ios.json
node cli.mjs validate --case examples/files.ios.json
```

真实设备执行前，先在指定设备打开被测应用并进入用例起点。使用专用测试设备和已授权的测试数据。工具不承担设备预约、安装、登录或账号绑定。

| 随附用例 | 起点 | 动作与验收 |
| --- | --- | --- |
| [系统设置](examples/settings.ios.json) | 设置首页，通用可见 | 进入通用，确认返回按钮和关于本机入口可见，返回首页 |
| [系统文件](examples/files.ios.json) | 中文界面，最近项目标签已选中 | 切换到浏览，再切回最近项目。两步都检查画面回退 |

普通终端默认使用 Argent。DEVICE 是已经就绪的 UDID 或 Android serial。不同驱动的控件树可能不同，运行前用 inspect 确认标识。以下命令假定设备已在设置首页。

```sh
node cli.mjs run --device "$DEVICE" --mode probe
node cli.mjs run --device "$DEVICE" --mode inspect --app com.apple.Preferences
node cli.mjs run --device "$DEVICE" --case examples/settings.ios.json
```

本地 T3 Device 面板使用已打开目标应用的绑定会话，PANEL 是面板返回的 agent-device 绝对路径。这里的批量取帧依赖本地 iOS 模拟器、Runner 截图、batch 和可实时读取的共享文件目录。

```sh
node cli.mjs run --device "$DEVICE" --panel "$PANEL" --case examples/settings.ios.json
```

## 接入另一个应用

1. 在测试设备打开目标界面。将 APP 设为真实的 bundle ID 或包名。运行 `node cli.mjs run --device "$DEVICE" --mode inspect --app "$APP"`，需要面板时追加 `--panel "$PANEL"`。只在可信终端用 `--labels` 显示文字。控件列表直接输出到终端，不写入报告。
2. 新建用例文件，可放在项目之外。以下是假想应用的例子。优先使用稳定的 id。Android 的资源标识一般需要写完整的包名前缀。
3. 先用 validate 检查，再用 run 执行。校验只检查配置格式，选择器是否真的匹配由设备执行验证。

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

| 字段 | 约定 |
| --- | --- |
| app | 前台包名必须完全一致。弹窗、截断树、前台不符都会中止 |
| steps | 按顺序执行，支持任意数量的断言和单击步骤 |
| tap | 可省略，省略时只验证 expect。按钮不可用、位置越界、匹配不唯一或复核时目标变化均不派发 |
| expect | 每步必填的非空数组，所有选择器均需唯一匹配。等待上限约 8 秒。选择器支持 id、label、kind、selected，至少填写 id 或 label。多字段按且匹配 |
| watch | 可选。开启后检查点击前目标矩形内的画面变化，适合选中态切换或该区域有明显变化的导航。持续动画、遮挡、布局移动均可能影响判定 |
| instruction | 可选。仅在模型模式下使用，描述该步骤的目标。缺省时使用选择器作为说明 |

JSON 只描述明确的动作和检查，不含脚本。当前动作集仅支持点击。滚动、输入、跨应用流程和仅有像素、没有控件节点的目标仍需扩展。不要用未经审核的用例触发交易、删除或对外发送等操作。

## 执行模式与集成

- 默认 hybrid 在本地检查控件和图像。无需模型密钥。
- 使用 `--mode agent --allow-crops` 必须显式允许传出目标裁片。为可信的 Chat Completions 兼容服务配置 VISION_URL、VISION_MODEL 和可选 VISION_TOKEN。只发送目标裁片与步骤说明，裁片也可能包含敏感内容。模型只可批准 tap 或拒绝 stop，不能自行生成坐标、增改步骤或决定验收结果。
- `node cli.mjs run --device "$DEVICE" --mode replay --file "$REVIEWED_FLOW"` 直接调用 Argent 检查并执行已审核的 YAML。回放的动作及限制由该 YAML 定义，不经过 JSON 运行器。
- 固定用例将 run 换成 submit 可后台执行。用 `node cli.mjs status "$RUN_ID"` 查询，`node cli.mjs stop "$RUN_ID"` 请求停止。停止后不能撤销已提交的动作，回执 unknown 时先检查现场。任务收尾后释放本地设备锁，不会关闭应用或强制退回首页。
- CI 使用 `node matrix.mjs "$MATRIX_FILE"`。参考 [矩阵模板](matrix.example.json)，每行一个独立 worker，设备不能重复。模板默认只探测。需执行时将行的 mode 改为 hybrid，添加 case 文件路径，路径相对启动目录。只使用可信服务和配置，凭据由环境变量提供。
- 作为 Node.js 库使用时，从 [index.mjs](index.mjs) 导入 runScenario。调用方负责设备独占和资源目录。自定义驱动提供 tree(signal)、capture(signal)、tap(frame, signal, ref)，分别返回标准化节点树、PNG 字节和动作回执。失败时抛错。矩形使用屏幕宽高归一化的 x、y、width、height。

```js
import { readFile } from 'node:fs/promises'
import { argent, runScenario } from './index.mjs'

const scenario = JSON.parse(await readFile(process.env.CASE_FILE, 'utf8'))
const driver = argent(process.env.DEVICE)
const result = await runScenario(scenario, { driver })
console.log(result.status)
```

## 证据与边界

报告保存在 `.runs/<id>/report.json`。退出码 0 通过、1 断言失败、2 需复核、3 执行错误、4 已停止。CLI 默认只保留测试名、统计、摘要和步骤状态。用 `--evidence` 才会写出观察区域的裁片，避免在用例名称中包含隐私数据。工具服务本身的产物留存遵循相应环境策略。

观察窗口内不反复读控件树。面板将一次点击和 24 张原图放在同一个批次，边写边解码。Argent 路径在点击后连续读取 SDK 截图。取图时间分别以本机文件写入或 SDK 返回为准，不是设备屏幕刷新时间。初始和最终样式的差异需达到 2% 像素，RGB 任一通道变化至少 24 计为不同。以最终样式首次出现为窗口起点，观察 2,000 毫秒。中途回到原样式则失败，样式不明确、覆盖不足、取图间隔、解码交付间隔或延迟超过 250 毫秒均需复核。参数尚未跨机型标定。

加 `--video` 可用 ffmpeg 独立核对录像的原始时间戳。录像单纯缺帧不覆盖完整的在线结论，任一来源发现回退均失败。没有观察的步骤不录制。更多结果见[验证记录](VERIFICATION.md)。
