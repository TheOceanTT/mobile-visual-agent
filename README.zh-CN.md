# Mobile Visual Agent

[English](README.md) · **简体中文**　｜　[使用指南](docs/GUIDE.zh-CN.md) · [技术参考](docs/REFERENCE.zh-CN.md) · [验收记录](docs/VERIFICATION.md) · [纯视觉回归](docs/GUIDE.zh-CN.md#纯视觉回归)

用自然语言操作手机，实时查看每一步，也能用 Excel 批量回归。即使最终画面正确，报告仍能标出中途闪回的那一帧。

![合成 MJPEG 回环测试报告，48 帧中第 6 帧闪回，三条用例分别失败、通过、需复核](docs/images/runtime.zh-CN.svg)

## Rust 直连手机 · 实验功能

打开直播间并设置 `APP` 和 `GEMINI_API_KEY`。[接好设备](docs/GUIDE.zh-CN.md#原生直连)后，Android 用 `scrcpy`，iPhone 可用[自研 XCTest Runner](ios/README.md)（`DRIVER=xctest`）或 `wda`。这条路径不需要 Node.js、Argent 或 FFmpeg。

```sh
cargo build --release --locked --features realtime
MVA=./target/release/mobile-visual-agent
DRIVER=scrcpy
"$MVA" live --driver "$DRIVER" --app "$APP" --allow-screen --allow-actions --companion \
  '打开商品列表，向上滑动一次，收起列表'
```

陪看页里逐步确认并保存用例。回到起始画面，把输出路径赋给 `CASE`，即可在本地回归。

```sh
"$MVA" run --driver "$DRIVER" --app "$APP" --allow-actions --visual-case "$CASE"
```

## Argent 快速开始

安装 [Rust](https://rustup.rs/) 和 [Node.js](https://nodejs.org/) 24.x（24.15 及以上）。最后一行离线检查模板，无需手机或模型密钥。

```sh
git clone https://github.com/TheOceanTT/mobile-visual-agent.git
cd mobile-visual-agent
cargo build --release --locked
npm ci --ignore-scripts --no-audit --no-fund
MVA=./target/release/mobile-visual-agent
"$MVA" test examples/suite.xlsx --check
```

### 实时陪看

安装 FFmpeg，打开简体中文 iOS「设置」首页。运行后打开终端中的 [Companion 链接](docs/GUIDE.zh-CN.md#实时陪看)，按空格暂停或继续，按 Esc 接管。

```sh
"$MVA" run --companion --case examples/settings.ios.json
```

### Gemini Live

安装 FFmpeg，在本机设置 [`GEMINI_API_KEY`](https://aistudio.google.com/apikey)，打开直播间。下面的命令允许发送整屏定位，随后只上传[观察区域](docs/GUIDE.zh-CN.md#gemini-live)。

```sh
"$MVA" live --allow-screen "观察直播间 30 秒，检查黑屏和闪烁"
```

### 直接说目标

[配置模型并授权画面](docs/GUIDE.zh-CN.md#一句话启动)，打开待测页面。观察中可以追问「刚才好像跳了一下，帮我回看一下」。

```sh
"$MVA" ask --companion "帮我看看流式输出是否流畅，是否持续居底"
```

### 运行测试集

下载 [Excel](examples/suite.xlsx) · [CSV](examples/suite.csv) · [Markdown](examples/suite.md) 模板。每行填写**用例编号、测试目标、预期结果**。下面的示例从简体中文 iOS 模拟器的「设置」首页开始。

```sh
"$MVA" test examples/suite.xlsx --app com.apple.Preferences --evidence
```

打开终端输出的 [HTML 报告](docs/GUIDE.zh-CN.md#观察报告)查看结果。测试集默认截图，可加 [`--live`](docs/REFERENCE.zh-CN.md#取帧与录像) 接入实时流。

---

**设备**　[iPhone 真机](docs/GUIDE.zh-CN.md#iphone-真机) · [设备支持](docs/GUIDE.zh-CN.md#设备支持) · [排障](docs/GUIDE.zh-CN.md#常见问题)<br>
**用例**　[自然语言操作](docs/GUIDE.zh-CN.md#自然语言任务) · [持续观察](docs/GUIDE.zh-CN.md#持续观察) · [联动检查](examples/linked-content.json) · [接入自己的应用](docs/REFERENCE.zh-CN.md#接入自己的应用)<br>
**开发**　[源码导航](docs/REFERENCE.zh-CN.md#运行器与设备驱动) · [第三方依赖](THIRD_PARTY.md) · [MIT](LICENSE)
