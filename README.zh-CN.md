# Mobile Visual Agent

[English](README.md) · **简体中文**

用一句话操作手机，或用 Excel 批量跑回归测试。运行器能捕捉点击后短暂闪回的画面，生成带失败帧的 HTML 报告。

![合成 MJPEG 回环测试报告，48 帧中第 6 帧闪回，三条用例分别失败、通过、需复核](docs/images/runtime.zh-CN.svg)

[Excel 模板](examples/suite.xlsx) · [CSV](examples/suite.csv) · [Markdown](examples/suite.md) · [完整指南](docs/GUIDE.zh-CN.md)

## 快速开始

准备 [Rust](https://rustup.rs/) 和 [Node.js](https://nodejs.org/) 24.x（24.15 及以上）。检查模板无需设备或模型密钥。

```sh
git clone https://github.com/TheOceanTT/mobile-visual-agent.git
cd mobile-visual-agent
cargo build --release --locked
npm ci --ignore-scripts --no-audit --no-fund
MVA=./target/release/mobile-visual-agent
"$MVA" test examples/suite.xlsx --check
```

## 直接说目标

[配置模型和画面授权](docs/GUIDE.zh-CN.md#一句话启动)后，打开待测应用。USB 连接的 iPhone、iOS 模拟器和 Android 设备均可自动发现。观察中还可以直接输入「刚才好像跳了一下，帮我回看一下」。

```sh
"$MVA" "帮我看看流式输出是否流畅，是否持续居底"
```

打开终端给出的 [HTML 报告](docs/GUIDE.zh-CN.md#观察报告)查看时间轴。设置 `MVA_EVIDENCE=1` 可附关键帧，`MVA_VIDEO=1` 可附选区录像。

想边看边操作？打开简体中文「设置」，运行 [实时陪看](docs/GUIDE.zh-CN.md#实时陪看) 示例，点击终端里的本机链接。

```sh
"$MVA" run --companion --case examples/settings.ios.json
```

## 运行测试集

每行一条用例，必填 **用例编号、测试目标、预期结果**。[视觉检查和恢复步骤](docs/GUIDE.zh-CN.md#运行测试集)可选。

在简体中文 iOS 模拟器上打开「设置」，确认能看到「通用」。多台设备时按编号选择模拟器。

```sh
"$MVA" test examples/suite.xlsx --app com.apple.Preferences --evidence
```

打开终端输出的 `html` 路径查看报告。默认使用截图，安装 FFmpeg 后可加 [`--live`](docs/REFERENCE.zh-CN.md#取帧与录像) 接入实时流。

[iPhone 真机](docs/GUIDE.zh-CN.md#iphone-真机) · [持续观察流式输出](docs/GUIDE.zh-CN.md#持续观察) · [自然语言操作](docs/GUIDE.zh-CN.md#自然语言任务) · [接入自己的应用](docs/REFERENCE.zh-CN.md#接入自己的应用) · [联动检查示例](examples/linked-content.json) · [设备支持](docs/GUIDE.zh-CN.md#设备支持) · [排障](docs/GUIDE.zh-CN.md#常见问题) · [源码导航](docs/REFERENCE.zh-CN.md#运行器与设备驱动) · [验收记录](docs/VERIFICATION.md)

[MIT + NO CLAUDE](LICENSE) · [第三方依赖](THIRD_PARTY.md)
