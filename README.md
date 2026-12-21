# Mobile Visual Agent

**English** · [简体中文](README.zh-CN.md)

Control a phone with a natural-language task or run regression tests from Excel. Catch brief UI reversals after taps and inspect failed frames in an HTML report.

![Synthetic MJPEG test report showing a one-frame reversal at 283 ms and three case outcomes](docs/images/runtime.svg)

[Excel template](examples/suite.xlsx) · [CSV](examples/suite.csv) · [Markdown](examples/suite.md) · [Full guide](docs/GUIDE.md)

## Quick start

Install [Rust](https://rustup.rs/) and [Node.js](https://nodejs.org/) 24.x (24.15 or later). Validate the template without a device or model key.

```sh
git clone https://github.com/TheOceanTT/mobile-visual-agent.git
cd mobile-visual-agent
cargo build --release --locked
npm ci --ignore-scripts --no-audit --no-fund
MVA=./target/release/mobile-visual-agent
"$MVA" test examples/suite.xlsx --check
```

## Ask in one sentence

[Configure the model and screen access](docs/GUIDE.md#one-sentence-tasks), then open the app. The runner discovers USB iPhones, iOS simulators and Android devices. While watching, type a follow-up such as “Did it just jump?”

```sh
"$MVA" "Check whether the reply streams smoothly and stays at the bottom"
```

Open the [HTML report](docs/GUIDE.md#observation-report) printed by the CLI. Set `MVA_EVIDENCE=1` for keyframes or `MVA_VIDEO=1` for a recording of the observed region.

For a [live companion](docs/GUIDE.md#live-companion), open Settings in Simplified Chinese, run this example and follow the local link in the terminal.

```sh
"$MVA" run --companion --case examples/settings.ios.json
```

## Test suites

Use one row per case. Fill in **id, task and expect**. [Visual checks and recovery steps](docs/GUIDE.md#test-suites) are optional.

Open Settings on an iOS simulator set to Simplified Chinese. With 通用 (General) visible, run the suite and choose the simulator if prompted.

```sh
"$MVA" test examples/suite.xlsx --app com.apple.Preferences --evidence
```

Open the `html` path printed by the CLI. The default uses screenshots. Install FFmpeg and add [`--live`](docs/REFERENCE.md#capture-and-video) for live video.

[Physical iPhone](docs/GUIDE.md#physical-iphone) · [Watch a streaming reply](docs/GUIDE.md#continuous-observation) · [Natural-language tasks](docs/GUIDE.md#natural-language-tasks) · [Test your app](docs/REFERENCE.md#add-your-own-app) · [Linked checks](examples/linked-content.json) · [Devices](docs/GUIDE.md#device-support) · [Troubleshooting](docs/GUIDE.md#troubleshooting) · [Source map](docs/REFERENCE.md#runtime-and-drivers) · [Verification](docs/VERIFICATION.md)

[MIT + NO CLAUDE](LICENSE) · [Third-party components](THIRD_PARTY.md)
