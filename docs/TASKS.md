# 用一句话操作手机

选择测试设备和应用，输入一句话。任务入口不需要用例文件。先按[快速开始](../README.zh-CN.md#快速开始)编译 Rust Release 版本并安装 Node.js 设备适配器依赖。DEVICE 是 UDID 或 Android serial。T3 本地 iOS 模拟器还需要给命令加上 `--panel "$PANEL"`，PANEL 为 Device 面板返回的绑定命令绝对路径，需先在该会话打开应用。普通终端默认走 Argent。

## 直接试用

以下命令使用中文版 iOS 设置。先确认当前在设置首页，能看到「通用」。`--open` 仅启动指定应用，应用可能恢复到上次的页面。

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --panel "$PANEL" \
  --app com.apple.Preferences --open \
  --task '打开通用，进入关于本机，读取 iOS 版本，返回两次' --expect 通用
```

成功时，命令行最后一行包含 status、readings 和报告路径。此例在模拟器上读到了 26.5。读取结果可能包含隐私信息，请在可信终端运行。

## 让 AI 自行选择下一步

| 方式 | 适用情况 | 发送的内容 |
| --- | --- | --- |
| local，默认 | 已知道要点哪些按钮，使用有限中文语法 | 本地解析，不请求模型 |
| model | 只描述目标，让模型按当前画面逐步选择操作 | 显式许可后发送任务、可见候选描述、选择状态和操作历史。整屏图片单独授权 |
| host | 已有能管理子进程的 AI 助手，由它直接观察和决策 | 通过标准输入输出交换候选描述和操作，不连接独立模型服务 |

### 已有模型服务

在运行环境配置 VISION_URL、VISION_MODEL 和按需设置的 VISION_TOKEN。地址须为兼容 Chat Completions 的完整 HTTPS 接口或本机回环 HTTP 地址。使用可信测试账号和服务。密钥不放入命令行或用例。

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --app com.apple.Preferences --open \
  --planner model --allow-ui \
  --task '找出键盘选项在哪一页，读出那一页的标题，再回到设置首页' --expect 通用
```

只有需要模型读整屏时，才追加 `--allow-screen`，并使用支持图片的模型。屏幕和控件文本可能包含个人数据，过滤可识别的敏感控件并不能脱敏整屏。未授权时不会发送整屏。模型调用失败时任务终止。

### 由当前对话中的 AI 操作

可以直接告诉具备终端和设备工具的助手「用 Mobile Visual Agent 帮我找一下键盘选项在哪个设置页面，读出页面标题，再回到设置首页」。助手用 host 模式持有交互进程，用户不用输入协议内容。

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --panel "$PANEL" --app com.apple.Preferences \
  --planner host --allow-ui --task '帮我找一下键盘选项在哪个设置页面，读出那个页面的标题，再回到设置首页' --expect 通用
```

该命令单独放在普通终端会等待宿主回复。宿主读取每行的 turn、task、nodes、history 和 prompt，按同一个 turn 回写一行决定。每次只操作一个当前页面的 ref。可选动作包括 tap、longPress、swipe、scroll、type、read、assert、wait、done、stop。详见[决策协议](../src/task/prompt.txt)。协议仅供程序对接。例如第 3 轮点击当前编号 7 可回写 `{"turn":3,"action":"tap","ref":7}`。编号跨轮失效。最终一行返回任务结果，读数由运行器从界面获取。

### 无模型环境

local 依次识别「打开、点击、进入、切换到、读取、查看、确认、检查、返回、返回两次」等指令，使用逗号或分号分隔，目标写可见控件全名或标识。例如「点击浏览，确认浏览，切换到最近项目」。返回依赖页面上可识别的返回控件。该模式不会推断未指定的中间路径。词法无法识别时在启动前拒绝，目标名称找不到时在相应步骤终止。

## 操作一处，检查另一处

假设当前列表有两条包含 Hello 的消息，第二条的正文有稳定标识 `body2`。替换为自己应用中的控件标识。下面的本地指令无需模型。

```sh
./target/release/mobile-visual-agent run --app "$APP" --live --evidence \
  --task '长按列表内的第2条包含Hello，点击翻译，观察body2变为「你好」，点击查看原文，观察body2恢复'
```

- 「观察」紧跟动作。写 `观察body2变化`检查画面改变、短暂回退和白闪。写 `观察body2变为「你好」`还会精确比较控件文字。同名控件可写 `观察第2个body变化`。 `观察body2恢复` 对照同一任务首次观察它时的原图。
- 「向下滚动列表」按手指方向拖动，结束时减速。「向左滑动卡片」保留惯性。需要再次滚动时再写一步。
- `点击搜索框，在搜索框输入「你好，世界」` 要求输入框有可识别的 ID，且输入时已确认焦点。只输入普通草稿，不按回车。使用 `ask` 时同样用 `输入「原文」` 明确授权内容，任务原文会发给模型。
- 使用模型可运行 `./target/release/mobile-visual-agent ask --app "$APP" --live --allow-ui --allow-actions '长按第二条包含 Hello 的消息，点击翻译，检查正文是否变成你好，有没有闪回'`。模型按当前页面选择动作和观察目标。检查报告中的观察帧数和判断。固定回归可用[完整示例](../examples/linked-content.json)强制指定观察区域和期望值。

## 判定与限制

- 每轮读取当前应用控件树和画面。CLI 加 `--live` 使用本地 Argent 预览，或以 [`--stream-url`](REFERENCE.zh-CN.md#取帧与录像) 指定视频源，默认使用截图。模型只能对当前候选提出单步动作。执行前复核前台应用、节点、位置和图像。模型等待期间检查候选区域变化。点击后等待控件树产生稳定变化，回执不明不会重发。
- Android 列表项和文字操作可按完整文字点击，例如「点击查看原文」。单写「查看原文」会按读取指令解析。Argent 未提供点击属性，普通正文也可能成为候选。点击后若控件树没有稳定变化，任务会报 `change_unconfirmed`。
- 未开放任意坐标、系统弹窗授权、跨应用、付款或发送。危险操作按控件类型和关键词拦截，无法保证识别所有副作用。只对授权的测试设备运行。
- 建议始终指定 `--expect`，要求任务结束时可见指定文字或控件 ID，完全匹配。模型必须引用当前节点才能结束。模型声称完成不能替代独立业务断言。复杂业务回归可继续使用 [固定用例](../README.md)。
- 最多 16 轮，单轮决策上限 45 秒，整项任务默认 120 秒。Ctrl+C 可停止。自然语言任务使用前台 run，不支持后台 submit、自动生成回放或 video。明确指定观察目标才做联动检查。加 `--evidence` 将观察裁片保存到报告中，可能包含个人信息。
- 命令行保留本地设备互斥和运行报告。报告记录步骤、候选编号、监测帧数和回执，不写入任务原文、读取值或整屏。终端、设备工具和模型服务有各自的留存策略。

## Node.js 调用

```js
import { argent, modelPlanner, runTask } from './index.mjs'

const driver = argent(process.env.DEVICE)
const plan = modelPlanner({
  endpoint: process.env.VISION_URL,
  model: process.env.VISION_MODEL,
  token: process.env.VISION_TOKEN
})
const { report, readings } = await runTask({
  app: process.env.APP, task: process.env.TASK, expect: process.env.EXPECT
}, { driver, plan, open: true })
console.log(report.status, readings)
```

库调用方负责设备互斥、账号隔离、服务授权和取消。省略 plan 时使用本地中文语法。可注入自己的异步计划函数，接收本轮观察内容、AbortSignal，以及显式设置 sendScreen 后的整屏 PNG。模型或宿主返回的结果仍须经过同一执行器复核。
