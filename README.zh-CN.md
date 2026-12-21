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

## 运行测试集

每行一条用例，必填 **用例编号、测试目标、预期结果**。[视觉检查和恢复步骤](docs/GUIDE.zh-CN.md#运行测试集)可选。

示例从简体中文 iOS 模拟器的「设置」首页开始。确认「通用」可见，再用第一条命令查找 UDID。

```sh
./node_modules/.bin/argent run list-devices --json
DEVICE='替换为模拟器的 UDID'
"$MVA" test examples/suite.xlsx --device "$DEVICE" --app com.apple.Preferences --evidence
```

打开终端输出的 `html` 路径查看报告。默认使用截图，安装 FFmpeg 后可加 [`--live`](docs/REFERENCE.zh-CN.md#取帧与录像) 接入实时流。

[自然语言操作](docs/GUIDE.zh-CN.md#自然语言任务) · [接入自己的应用](docs/REFERENCE.zh-CN.md#接入自己的应用) · [设备支持](docs/GUIDE.zh-CN.md#设备支持) · [排障](docs/GUIDE.zh-CN.md#常见问题) · [验收记录](VERIFICATION.md)

[MIT + NO CLAUDE](LICENSE) · [第三方依赖](THIRD_PARTY.md)
