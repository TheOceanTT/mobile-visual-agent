# Mobile Visual Agent

**English** · [简体中文](README.zh-CN.md)　|　[Guide](docs/GUIDE.md) · [Reference](docs/REFERENCE.md) · [Verification](docs/VERIFICATION.md) · [Vision-only replay](docs/GUIDE.md#vision-only-replay)

Control a phone with natural language, watch each action live, or run regression tests from Excel. The report can flag a single frame that reverted even when the final screen looks correct.

![Synthetic MJPEG test report showing a one-frame reversal at 283 ms and three case outcomes](docs/images/runtime.svg)

## Direct Rust drivers · Experimental

Open a livestream and set `APP` and `GEMINI_API_KEY`. [Connect the device](docs/GUIDE.md#direct-drivers) using `scrcpy` for Android or the [standalone XCTest runner](ios/README.md) (`DRIVER=xctest`) or `wda` for iPhone. This path runs without Node.js, Argent or FFmpeg.

```sh
cargo build --release --locked --features realtime
MVA=./target/release/mobile-visual-agent
DRIVER=scrcpy
"$MVA" live --driver "$DRIVER" --app "$APP" --allow-screen --allow-actions --companion \
  'Open the product list, swipe up once, close the list'
```

Approve each step in Companion and save the case. Return to the start screen, set `CASE` to the printed path and replay locally.

```sh
"$MVA" run --driver "$DRIVER" --app "$APP" --allow-actions --visual-case "$CASE"
```

## Argent quick start

Install [Rust](https://rustup.rs/) and [Node.js](https://nodejs.org/) 24.x (24.15 or later). The last command checks the template offline without a device or model key.

```sh
git clone https://github.com/TheOceanTT/mobile-visual-agent.git
cd mobile-visual-agent
cargo build --release --locked
npm ci --ignore-scripts --no-audit --no-fund
MVA=./target/release/mobile-visual-agent
"$MVA" test examples/suite.xlsx --check
```

### Live companion

Install FFmpeg and open the iOS Settings home page in Simplified Chinese. Follow the [Companion link](docs/GUIDE.md#live-companion) in the terminal. Press Space to pause or resume, or Esc to take over.

```sh
"$MVA" run --companion --case examples/settings.ios.json
```

### Gemini Live

Install FFmpeg, set [`GEMINI_API_KEY`](https://aistudio.google.com/apikey) locally and open a livestream. This command shares the full screen for localization, then only the [selected region](docs/GUIDE.md#gemini-live).

```sh
"$MVA" live --allow-screen "Watch the livestream for 30 seconds and check for black frames or flicker"
```

### Ask in one sentence

[Configure the model and screen access](docs/GUIDE.md#one-sentence-tasks), then open the app. During observation, ask a follow-up such as “Did the reply just jump?”

```sh
"$MVA" ask --companion "Check whether the reply streams smoothly and stays at the bottom"
```

### Test suites

Download the [Excel](examples/suite.xlsx), [CSV](examples/suite.csv) or [Markdown](examples/suite.md) template. Fill in **id, task and expect** for each case. This example starts on the Settings home page of an iOS simulator in Simplified Chinese.

```sh
"$MVA" test examples/suite.xlsx --app com.apple.Preferences --evidence
```

Open the [HTML report](docs/GUIDE.md#observation-report) printed by the CLI. Suites use screenshots by default. Add [`--live`](docs/REFERENCE.md#capture-and-video) for live video.

---

**Devices**　[Physical iPhone](docs/GUIDE.md#physical-iphone) · [Device support](docs/GUIDE.md#device-support) · [Troubleshooting](docs/GUIDE.md#troubleshooting)<br>
**Tests**　[Natural-language tasks](docs/GUIDE.md#natural-language-tasks) · [Continuous observation](docs/GUIDE.md#continuous-observation) · [Linked checks](examples/linked-content.json) · [Test your app](docs/REFERENCE.md#add-your-own-app)<br>
**Development**　[Source map](docs/REFERENCE.md#runtime-and-drivers) · [Third-party components](THIRD_PARTY.md) · [MIT](LICENSE)
