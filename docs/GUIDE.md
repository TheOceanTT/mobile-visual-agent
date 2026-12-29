# User guide

[Project home](../README.md) · [简体中文](GUIDE.zh-CN.md)

[Quick start](#quick-start) · [Let AI choose the steps](#natural-language-tasks) · [Live video](#live-video) · [Continuous observation](#continuous-observation) · [Run a suite](#test-suites) · [Run a regression test](#e2e-tests) · [Troubleshooting](#troubleshooting) · [Device support](#device-support)

## Quick start

**Using a coding assistant such as Codex?** Open this repository in an assistant with terminal and test device access. Paste the request below. The local parser needs no separate model key.

> Use Mobile Visual Agent in this checkout to read the iOS version on a running iPhone simulator set to Simplified Chinese. Check that the release binary and Node.js dependencies are installed. Start at the Settings home screen, run the local task “打开通用，进入关于本机，读取 iOS 版本，返回两次” and verify that 通用 is visible at the end. If using the T3 Device panel, use the command bound to this session. Report the version and result without changing any settings.

**Using a terminal?** Run the following steps in the same shell. Install Git, [rustup](https://rustup.rs/) and [Node.js](https://nodejs.org/) 24.x (24.15 or later) with npm. The iOS simulator example also requires a Mac with Xcode and an iOS Simulator runtime.

### 1. Install and check the runner

If you already cloned the repository, start at the third line from its root. The project pins Rust 1.94.1.

```sh
git clone https://github.com/TheOceanTT/mobile-visual-agent.git
cd mobile-visual-agent
cargo build --release --locked
npm ci --ignore-scripts --no-audit --no-fund
MVA=./target/release/mobile-visual-agent
"$MVA" validate --case examples/settings.ios.json
```

Expect `{"steps":3,"valid":true}`. This confirms that the runner can parse the three-step scenario. No device has been touched.

**No device available?** Install FFmpeg with libx264, then run `node --test test/live.test.mjs`. Local HTTP and TCP servers feed encoded video to the Rust CLI and simulate device controls and model responses. No API key is needed. Streaming tests are marked skipped if FFmpeg is missing.

### 2. Choose a device

Open Simulator on your Mac and start an iPhone simulator set to Simplified Chinese. Open **Settings** at the top level with **通用** (General) visible. Choose **one** of the following connections.

**Regular terminal with Argent.** Foreground commands select the only available device. If several match, enter a number or press `q` to cancel. Define this helper for the examples below.

```sh
mva_run() {
  "$MVA" run "$@"
}
```

For scripts, pin the device with `--device` or `export DEVICE=device-id`. The flag takes priority. Run `./node_modules/.bin/argent run list-devices --json` only if you need an ID. Background submissions, Argent replay, panel sessions and actions paired with a separate feed require a pinned device.

<details>
<summary><strong>Using the T3 Device panel?</strong> Use this definition instead</summary>

Ask the assistant to select the simulator with `device_list` and `device_open`, then open Settings in the bound session. Replace the placeholders with the device ID and absolute `agentDevice.command` path returned for that session.

```sh
DEVICE='replace-with-the-panel-device-id'
PANEL='replace-with-the-absolute-agent-device-path'
mva_run() {
  "$MVA" run --device "$DEVICE" --panel "$PANEL" "$@"
}
```

This is the path used in the simulator verification below. Batch capture requires a local iOS simulator, Runner screenshots, batch support and a shared directory readable as files arrive.

</details>

### 3. Read the iOS version

Run `mva_run --mode probe` first. A result of `"status":"pass"` confirms device discovery. Keep Settings in the foreground and run the following command. The local parser uses Chinese verbs, so keep the task in Chinese. It means “Open General, go to About, read the iOS version, then go back twice.”

```sh
mva_run --app com.apple.Preferences \
  --task '打开通用，进入关于本机，读取 iOS 版本，返回两次' \
  --expect 通用
```

The simulator should return to the Settings home screen. The last terminal line includes these fields. Your version may differ. The run ID and report path are omitted here.

```json
{"status":"pass","readings":[{"label":"iOS版本","value":"26.5"}]}
```

- `readings` contains values read from controls. **The version appears in the terminal output only.** Task reports omit the values.
- `--expect 通用` independently checks that General is visible at the end. A successful read can still fail this check if navigation ends on the wrong page.
- `file` points to the report. Open it to inspect the steps or pass the returned `id` to `"$MVA" status "run-id"`.

## Direct drivers

Build with `cargo build --release --locked --features realtime`. WDA alone works without the feature. Open the start screen and set `APP` to the foreground package or bundle ID.

- **Android** uses `--driver scrcpy`. Install ADB, authorize debugging and pass `--device SERIAL` if multiple devices are online. SkyPhone downloads and verifies scrcpy-server 5.1 on first use. Supply `SKYPHONE_SCRCPY_SERVER` to preinstall it. A stale static stream triggers a screenshot check before input.
- **iPhone · XCTest** uses [`--driver xctest`](../ios/README.md). The standalone iOS 17+ UI test bundle sends JPEG frames and accepts coordinate gestures on one authenticated loopback connection. Keep the target app in the foreground.
- **iPhone · WDA** uses `--driver wda`. Sign and start a dedicated [WebDriverAgent](https://github.com/appium/WebDriverAgent) instance. Forward both control and MJPEG from the same device. Defaults are `MVA_WDA_URL=http://127.0.0.1:8100` and `MVA_WDA_MJPEG_URL=http://127.0.0.1:9100`. Change both endpoints to switch phones. Omit `--device`. Startup checks the stream against a screenshot. Identical screens cannot prove device identity.
- **Inference** defaults to `--provider gemini` with `GEMINI_API_KEY`. It shares numbered full screens and labels with Gemini Live and samples changed frames at most once per second during inference. For an image-capable Chat Completions endpoint, use `--provider compatible` with `VISION_URL`, `VISION_MODEL` and optionally `VISION_TOKEN`. HTTP sends one decision image per turn. Use authorized screens only.
- **Takeover** in the [quick start](../README.md) lets you replace a goal during planning or approval. Previous approvals expire. Dispatched actions cannot be undone. The new goal starts from the current screen. Redirected runs require review and never save a baseline. Unattended discovery with `--save-visual-case` in place of `--companion` requires unique text recognized by macOS Vision.
- **Replay** binds native v2 cases to the app, platform, video size, input size and rotation. Record again after geometry changes. Replay needs no model, screen uploads or UI tree. Store crops privately and use trusted cases only. Use full-screen, uncropped video for low-risk taps, holds and swipes.
- **Verification** records before/after frame numbers, driver receipts and timings in HTML and regions in JSON. Replay requires a changed, stable matching result region even when the driver acknowledges the gesture. Verification covers only the chosen region. Exit codes are pass 0, fail 1, review 2, error 3 and stopped 4.

The following Argent flow retains v1 cases. Record and replay with the same driver family.

## Vision-only replay

**Experimental.** Install FFmpeg, set `GEMINI_API_KEY` and the app ID in `APP`, and open the start screen on the test device. For discovery, write one navigation action per clause and specify swipe direction. Replace the sample labels with visible text.

```sh
"$MVA" live --vision-only --app "$APP" --allow-screen --allow-actions --save-visual-case \
  'Tap SHOP to open the product list, swipe up once, verify ITEM C and ITEM D appear, tap CLOSE, verify the LIVE page is back'
```

After a pass, set `CASE` to the printed path to `visual-case.json` (the `visualCase` field with `--json`). Return to the start screen. Replay needs no model key and never falls back to a UI tree.

```sh
"$MVA" run --live --vision-only --app "$APP" --visual-case "$CASE" --allow-actions
```

- Discovery sends the full screen, numbered crops and screen-derived text to Gemini Live. Use approved test screens only. Omit `--allow-ui` and unset `MVA_ALLOW_UI`. Replace `--save-visual-case` with `--companion` to approve individual actions and choose whether to save at the end.
- Cases contain real screen crops. Keep them private and run only trusted files. Replay checks app, platform and video dimensions, relocates targets and verifies the recorded result region in place. It does not verify every field independently. Record again after changes in layout, language, theme or version.
- Designed for Android with local ADB and iOS simulators. Physical device validation is pending. Use full-screen streams without letterboxing or rotation. Unattended discovery requires unique text recognized by macOS Vision. Other hosts or unlabelled targets require companion approval. Physical iPhones support read-only observation without an app ID. HarmonyOS is unsupported in this mode. Use only for low-risk navigation. No text entry or transactions.

## Gemini Live

Install FFmpeg and connect a test device. Get a key with [Gemini Live](https://ai.google.dev/gemini-api/docs/live) access from [Google AI Studio](https://aistudio.google.com/apikey). Open a livestream, then run these commands in zsh. The key prompt hides your input.

```zsh
read -rs 'GEMINI_API_KEY?Gemini API Key: '
export GEMINI_API_KEY
"$MVA" live --allow-screen "Watch the livestream for 30 seconds and check for black frames or flicker"
```

- `live` selects `gemini-live-1` without `VISION_*` settings. The goal, full-screen localization image and subsequent crops go to Google. API charges may apply. `ask` keeps its existing model. The separate `--live` flag selects the device video source only.
- Observation is read-only by default. Add `--allow-ui --allow-actions` to share filtered labels and action screenshots and permit guarded in-app actions. Existing `MVA_ALLOW_*` permissions also apply. Supply `--app` for physical iPhone actions. Add `--companion` for the viewer. During observation, type a follow-up about the last five seconds.
- Observation uses one WebSocket, targeting at most one PNG per second. Each decision combines a chronological grid of keyframes with local frame metrics. Rust validates frame references in tool results, sampling gaps and coverage. In the report, `summary.frames` counts local samples and `gemini.videoFrames` counts images sent during observation. Neither measures device rendering FPS.

### Wait for a target

```sh
# Local planner. Screen data and labels stay on the host.
"$MVA" run --app "$APP" --live --task '等待「详情」出现后点击，确认商品信息'

# Use authorized test data. Gemini receives screen images and UI labels.
"$MVA" live '点击「商品」，再点击「详情」，确认商品信息' --app "$APP" --allow-screen --allow-ui --allow-actions
```

Routing uses a separate connection. Action planning reuses one socket per goal. With screen access, Gemini receives changed frames during inference, conditional waits and device calls. Decisions and previews share one video slot per second. Pausing suspends new previews. The runtime validates up to four ordered follow-ups before dispatching the first action. It can locate the next target while confirming the previous outcome and still checks a fresh tree before dispatch. A proactive signal only wakes local checks. Use the literal syntax `点击「label」` (tap) or `长按「label」` (long press) to authorize a conditional action. The target must be unique, actionable and match exactly. Conditions expire after 100–5000 ms, with 5 seconds for local commands. Taking over or switching tasks discards pending plans.

The `uiTree` report counts reads, lookup cache hits, patches and reused nodes. Lookup can reuse a tree for 350 ms if the app and screen are unchanged and the operator has not taken over. Patches travel between the Argent bridge and Rust. The device still returns full trees. Step fields `planned`, `prefetched` and `gate` record queue length, early target lookup and the companion approval policy.

Combine `"expect":[{"label":"Title"}]` and `"expectAbsent":[{"label":"Menu"}]` to verify a menu closes on the same page. Step timing reports `dispatchMs` from step start, including any human preview time. Both `ackMs` and `responseMs` start at dispatch and end at the driver receipt and outcome check respectively. These intervals overlap.

To skip full-screen localization, use the read-only command below. It uploads only the middle half of the screen by height. `--evidence` saves selected crops with the local report.

```sh
"$MVA" observe --gemini --live --allow-screen --region 0,0.25,1,0.5 --seconds 30 --task "Check for flicker" --evidence
```

## One-sentence tasks

Build the binary and install dependencies as above. Install FFmpeg and choose a Chat Completions endpoint that accepts multiple images. Replace the example URL and model name, and provide `VISION_TOKEN` through the environment if needed.

```sh
export VISION_URL='https://example.com/v1/chat/completions'
export VISION_MODEL='your-vision-model'
export MVA_ALLOW_SCREEN=1
"$MVA" "Check whether the reply streams smoothly and stays at the bottom"
```

Alternatively, run `"$MVA"` and type your goal. The model receives the goal first and selects a one-off task or continuous observation, platform and duration. You can specify 2 to 300 seconds in your sentence. Trigger the reply manually after the start message. While watching, type “Did it just jump?” in the same terminal. Follow-ups inspect up to 6 images sampled from the last 5 seconds. They cannot control the phone. A discrepancy between a clean main run and an anomalous replay prompts review.

- **Device**  The runner discovers [USB iPhones](#physical-iphone), iOS simulators and Android devices. Say “Watch the reply on my physical iPhone” or “Open details on the iOS simulator” to narrow the list. Run `unset DEVICE` to clear a previous selection. Use `MVA_STREAM_URL` alone for a read-only feed.
- **Images**  `MVA_ALLOW_SCREEN=1` permits sending the full screen to locate the target, followed by crops during observation. The region stays fixed. Switching apps can expose other content. Use [manual regions](#continuous-observation) to restrict the first upload. Set `MVA_EVIDENCE=1` to save selected images and inspect them in the report. Images are not saved by default.
- **Actions**  Taps are disabled by default. Set both `MVA_ALLOW_UI=1` and `MVA_ALLOW_ACTIONS=1` to share filtered controls and allow in-app navigation. Try “Open details and read the status”. When observation needs navigation, the runner checks the destination again. Physical iPhone actions foreground the app specified by `APP`. On other devices, set `APP` to verify the foreground package. Use non-sensitive test data.
- **Output**  By default the CLI prints a Chinese answer and the HTML report path. Scripts can use `"$MVA" ask --json "your goal"`. Use `ask --allow-screen`, `--allow-ui`, `--allow-actions` and `--evidence` for one-off permissions. Environment grants remain in effect until unset.

## Natural-language tasks

The first example specifies each step. To give a goal and let AI find the route, choose a host assistant or a model endpoint.

| Goal | Use | Requirements |
| --- | --- | --- |
| Follow known taps, reads and back actions | Default `local` | Limited Chinese grammar and exact control labels or IDs, no model |
| Let the assistant in this chat choose each step | `--planner host --allow-ui` | An assistant that can read and write a running process's standard streams |
| Send a goal directly to a model | `--planner model --allow-ui` | A Chat Completions compatible endpoint |
| Repeat the same actions and check for flicker | [Fixed scenario](#e2e-tests) | `--case` and a scenario file, no model required |

**With an existing assistant**, send this request in chat. The assistant handles the turn-by-turn protocol. Running the host command in a terminal alone waits for a response and eventually times out.

> Use Mobile Visual Agent in host mode. Start at the Settings home screen on the Chinese simulator, find which page contains the Keyboard entry, read that page title, then return to Settings. You may read the candidate controls and action history. Choose one action per turn and verify the final screen with `--expect 通用`.

**With a model endpoint**, set `VISION_URL` to the full HTTPS endpoint (replace `https://example.com/v1/chat/completions` with your service URL), `VISION_MODEL` to the model name, and `VISION_TOKEN` if authentication is required. HTTP is allowed only on loopback. The example assumes a model that understands English goals and Chinese UI labels.

```sh
mva_run --app com.apple.Preferences --planner model --allow-ui \
  --task 'Find the page containing Keyboard, read its title, then return to Settings.' \
  --expect 通用
```

`--allow-ui` shares the task, candidate controls, selection state and action history with the host or model. Full screenshots require `--allow-screen` in model mode and an image-capable model. Use authorized test data and a trusted service.

While the AI decides, the runner samples tappable regions. It refuses an outdated tap if the target changed, even if it later looked the same. Tasks allow 16 turns, 45 seconds per decision and 120 seconds overall. The [task guide](TASKS.md) covers the host protocol and local grammar in Chinese.

## Continuous observation

Open the target screen, install FFmpeg and configure `VISION_URL`, `VISION_MODEL` and any required `VISION_TOKEN` as described under [Natural-language tasks](#natural-language-tasks). Use a Chat Completions endpoint that accepts multiple PNGs per request. The observer does not launch apps, read the UI tree or touch the device. When the terminal prints `Observing`, trigger a long reply on your phone.

```sh
"$MVA" observe --live --seconds 30 --allow-screen \
  --task 'Check whether the reply streams continuously, stays at the bottom and avoids sudden backward jumps'
```

- For an existing local feed, replace `--live` with `--stream-url http://127.0.0.1:9100/` or a loopback TCP address serving raw H.264. This path only needs the Rust binary and FFmpeg. It cannot verify the device or app behind that feed.
- `--allow-screen` permits sending the task, motion data and selected frames to the configured endpoint. This includes the entire screen by default, even if you switch apps. Add `--region 0,0.12,1,0.72` to limit analysis and uploads to normalized left, top, width and height. Adjust it to the message list, excluding the header and composer. Only `--evidence` saves the selected PNGs beside the report.
- Observe for 2 to 300 seconds, default 30. The initial baseline takes about 1 second and normal changes use 2-second windows. Reversions, direction changes, jumps and resumed motion can trigger immediate inference. Repeated automatic requests are spaced by at least 250 ms except for the final window. Each request contains up to 6 frames and 16 motion summaries. While one request runs, local analysis continues and merges changes into the next window. After capture ends, the current and final requests may still need to finish. Each request has a 45-second timeout.
- The CLI lists time ranges and model findings such as `stall`, `detached`, `jump` and `flicker` in `summary.findings`. Each window reports its strongest finding. In the JSON at `file`, match frame numbers in `windows[].result` to `samples` and any saved images.
- `dy` estimates vertical displacement, positive downward. `bottomGapPx` measures the distance from the lowest detectable edge to the bottom of the selected region. Both use decoded pixels and can be null. `resumedAfterMs` records a return to visible change after at least 500 ms. These signals cannot establish the actual scroll offset or distinguish rendering stalls from network delays.
- No confirmed activity, gaps over 250 ms, incomplete event coverage or an uncertain model judgment produce `review`. A reported anomaly takes priority and produces `fail`. A disconnected stream, invalid reply or reference to an unsent frame produces `error`. Sampling and frame selection can still miss brief changes.

## Observation report

Open `report.html` in a browser. Select a finding, graph or timeline position to seek, or enlarge the nearest keyframe. The HTML works offline by itself. In `ask --json` and `observe` output, `html` points to this file and `file` points to the JSON report.

By default the report contains measurements and decisions only. With a configured model you can include media for one run.

```sh
"$MVA" ask --allow-screen --evidence --video "Watch for 20 seconds and check if the reply stays at the bottom"
```

- `--evidence` or `MVA_EVIDENCE=1` saves selected PNGs. `--video` or `MVA_VIDEO=1` saves a silent MP4. The environment variables apply to one-sentence tasks only. Pass the flags explicitly for `observe`.
- Recording requires FFmpeg with libx264. Only the observation region after localization is recorded. Manual `observe` defaults to the full screen. Playback uses 30 fps sampled by decoder arrival time. Check the original measurements and keyframes for very brief changes.
- The HTML embeds copies of the media saved in the run directory. Longer recordings increase file size. Check for sensitive content before sharing. Deleting the sidecar files leaves the embedded copies intact.

## Test suites

Use the [Excel workbook](../examples/suite.xlsx), [CSV file](../examples/suite.csv) or [Markdown table](../examples/suite.md). Each row is one case. The first three fields are required. These examples start on the Simplified Chinese iOS Settings home screen.

| 用例编号 | 测试目标 | 预期结果 | 视觉检查 | 恢复步骤 |
| --- | --- | --- | --- | --- |
| TC001 | 打开通用 | 显示关于本机 | 无回退 |  |
| TC002 | 打开通用，进入关于本机，读取 iOS 版本 | BackButton | 无异常弹窗 | 返回两次 |
| TC003 | 确认通用 | 通用 | 无 |  |

Run these from the project root. The first command validates all rows offline. The second runs the suite on the selected device. Open the starting page first.

```sh
./target/release/mobile-visual-agent test examples/suite.xlsx --check
./target/release/mobile-visual-agent test examples/suite.xlsx \
  --app com.apple.Preferences --evidence
```

- **Device**. The default uses Argent screenshots. Add `--live` for local Argent streaming. T3 users should add `--device "$DEVICE" --panel "$PANEL"` and optionally `--stream-url`. Exported `DEVICE` and `APP` can replace the corresponding flags.
- **Goals**. The default parser accepts Chinese commands such as 打开, 点击, 读取, 确认 and 返回. For free-form tasks, [configure a model](#natural-language-tasks), use `--planner model` for both validation and execution, and pass `--allow-ui` at execution. Full screens require `--allow-screen`.
- **Expectations**. Use a visible label, control ID, `显示关于本机` (About is visible), or `选中:浏览` (Browse is selected). The runtime checks the final controls independently. English headers are `id,task,expect,visual,reset`. Use the first worksheet, UTF-8 CSV or a Markdown table with outer pipes.
- **Visual checks**. `reversion` checks each tapped region for a return to its earlier appearance. It cannot detect every flicker. `white` flags a frame if at least 98% of pixels have all RGB channels at or above 245. Light pages can trigger false positives. Both checks return `review` for insufficient samples. `no-alert` relies on alerts reported when reading the UI tree. Leave blank or use `none` for no additional check.
- **Combined checks**. Pair `点击翻译，观察body变化` with `white` to check the body and full screen on the same frames, or with `reversion` to check the body and tapped region. Step details and `process.checks` show both results. A failure takes precedence over review. Both checks must pass for the step to pass.
- **Recovery**. One device and optional stream serve the whole suite. After each case the runtime compares visible controls and selection with the starting page. If they differ, it runs the local reset commands, or tries up to eight Back actions when reset is blank. Each case has 120 seconds and recovery has 60 seconds. This does not roll back data. Dynamic labels can prevent a match.
- **Results**. The next case runs after a failed assertion if recovery succeeds. Failed recovery, an unknown action receipt or a device error stops execution and marks remaining rows `skipped`. The CLI prints counts and paths to `report.html` and `report.json`. Use `--evidence` to save the target crop from a failed visual sample. Keep sensitive data out of case IDs.

## E2E tests

Use `--case` to repeat the same checks before each release. Open the Settings home screen, then run this scenario. **It checks navigation and visual changes, without reading the iOS version.**

```sh
mva_run --case examples/settings.ios.json
```

| Included scenario | Start here | What it checks |
| --- | --- | --- |
| [Settings](../examples/settings.ios.json) | Settings home with General visible | Open General, verify About and Back, then return home |
| [Files](../examples/files.ios.json) | Chinese Files with 最近项目 (Recents) selected | Switch to 浏览 (Browse) and back, checking both transitions for reversals |

For the second example, open Files first, then run `mva_run --case examples/files.ios.json`. Panel users should open the app in the same bound session.

**To test your app**, open the target page and set `APP` to its bundle ID or package name. Run `mva_run --mode inspect --app "$APP"` for control IDs, then follow the [custom scenario example](REFERENCE.md#add-your-own-app). Argent supports long presses, swipes, scrolling, text entry and [linked content checks](../examples/linked-content.json) inside one app.

## Live companion

Install FFmpeg and connect Argent. The first example starts on the Simplified Chinese Settings home page. For the second, set `APP` and replace the task with your own labels.

```sh
./target/release/mobile-visual-agent run --companion --case examples/settings.ios.json
./target/release/mobile-visual-agent run --companion --app "$APP" --task '点击设置，确认通用'
```

For a model-driven session, configure your model endpoint, open a test live room and set `APP` to the package ID. This shares filtered UI controls and screen images with your configured model.

```sh
./target/release/mobile-visual-agent run --companion --app "$APP" \
  --planner model --allow-ui --allow-screen --task 'Switch live rooms three times and read each room title'
```

Open the **Companion** link printed in the terminal and click 开始运行. The loopback link contains a temporary control key. Keep it private. The authenticated viewer pushes previews over one connection, checking for new frames every 33 ms. A slow viewer skips outdated previews independently of analysis. Preview alone does not send images to a model.

- **Watch** the green action target and dashed blue observation region. Back, tabs, swipes and scrolling go straight to final checks. Ordinary actions get a 750 ms preview. Typing and actions flagged as risky require one-time approval (仅批准这一次). Approval does not override forbidden actions or final checks. A changed target turns red even if the original image returns.
- **Take over** with Space to pause or resume, or Esc to pause. Operate the phone directly. Video and timeouts continue. Actions already sent cannot be recalled. Resume still requires a valid target. Click 结束任务 to cancel. Closing the tab leaves the run active.
- **Temporary tasks (临时任务)** are available during local and model-planned tasks. Local tasks accept [Chinese commands](TASKS.md). Model tasks accept natural language and include the suspended goal and completed steps as context. After success, click 继续原任务 to re-read the current screen and continue at the next unfinished step. No navigation rollback or app relaunch occurs. One level is supported. Failure or review ends the run.
- **Replace plan (替换计划)** runs a local command and abandons the original plan. Successful replacements yield `review / operator_redirect`. Fixed cases and host tasks only support this replacement option.
- **Look back (回看)** pauses a model task with `--allow-screen` and sends the question and up to six sampled full-screen images from the last five seconds. Resume manually after the reply. Avoid switching to private screens during a session.
- **Event checks (异常送检)** are off by default for model tasks and also require screen permission. When enabled, the observer sends extra full-screen samples for motion events in parallel with planning. Check `sessionWindows` and `replays` in the report. An anomaly changes an otherwise successful task to review. The session ends with the task and shares its timeout.
- **Observe** with `ask --companion` or `observe --live --companion` under the existing model permissions. Ask about the last five seconds of the selected region. The question and crops go to the configured model. The observation panel allows stopping but cannot dispatch device actions. Follow-ups use buffered frames even while the screen is idle. Fewer than two frames in the last five seconds produces an insufficient-samples notice.

The companion enables live video for `run` and `ask`. An explicit `--stream-url` works where supported. Use foreground sessions only. Background submissions, T3 panels and suites are unsupported. The link expires at the end of the run. Check the terminal and HTML report for results.

## Live video

With local Argent set up as above and FFmpeg installed, open the Simplified Chinese Settings home screen and run either command. Check that `ffmpeg -version` works in the same shell.

```sh
mva_run --live --case examples/settings.ios.json
mva_run --live --app com.apple.Preferences --task '打开通用，返回' --expect 通用
```

`--live` reads USB frames on iPhone and discovers the Argent preview on simulators and Android. With a T3 panel or a separate video source, use [`--stream-url`](REFERENCE.md#capture-and-video) for MJPEG or H.264 from the same device. Omitting both flags keeps screenshot mode. A lost stream stops new actions and reports an error.

The runtime continuously decodes frames and keeps the latest eight. While a decision is pending it checks each candidate region on every frame. A one-frame change invalidates the affected tap even if the region recovers. The model receives authorized inputs once per decision. Watched taps can capture transitions before the device acknowledges the action.

**Actual output from a [loopback run](../test/live.test.mjs)** with synthetic MJPEG and a 900 ms tap acknowledgment delay is shown below. Frame 17 reverted and frame 18 recovered. The final UI assertion succeeded, but the visual check failed. Times start at the first locally decoded frame.

```json
{"stream":{"buffered":8,"capacity":8,"error":null,"frames":60,"keyframes":4,"latestKeyframe":18,
"recentKeyframes":[{"ms":0,"seq":1},{"ms":612,"seq":12},{"ms":892,"seq":17},{"ms":948,"seq":18}],
"source":"mpjpeg"},"monitored":8,"verdict":"visual_reverted"}
```

## Visual checks

Add `"watch": true` to a tap in a fixed scenario. The runtime crops the original target region from each sample and checks two seconds starting at the first match with the final appearance. For a separate target, try `--task "点击翻译，观察body变化"` with a button labeled 翻译 and a content node with ID body.

- **Fail** if a sample returns to the original appearance or the UI assertions fail.
- **Review** if the transition is ambiguous, coverage is too short, or sampling gaps, delivery gaps or decoding lag exceed 250 ms.
- **Pass** when the assertions hold and the samples cover the window without a detected reversal.

Each step budgets 64 MiB for historical crop pixels shared across reversal checks. Identical consecutive crops share storage and retain individual timestamps. Missing pixels in the decision window yield `review / frame_budget_exceeded`. Detected reversals and white screens still fail. Decoding, active frames and reports use additional memory.

In the [Rust simulator run](VERIFICATION.md), each watched step produced 17–20 samples in two seconds. Events between samples can be missed. Animations, overlays and moving layouts can make a result inconclusive.

## Reports and CI

Each device run writes `.runs/<id>/report.json`. Use the exit code in CI.

| Exit | Status | Meaning |
| --- | --- | --- |
| 0 | `pass` | Checks passed. |
| 1 | `fail` | An assertion failed or a visual reversal was detected. |
| 2 | `review` | The evidence was inconclusive. Inspect the step before accepting it. |
| 3 | `error` | Execution failed. Check the reason and device state. |
| 4 | `stopped` | A stop was requested. |

Keep secrets in environment variables. UI labels, readings, crops and screenshots can contain private data. Structured fields omit the task and read values. Authorized media can still include sensitive content. For fixed tests, `--evidence` saves sampled crops. Device tools and model services have their own retention policies.

## Troubleshooting

| Symptom | First check |
| --- | --- |
| `mva_run` or another command is missing | Return to the repository root and define `MVA` and the step 2 function again in this shell. New terminals do not inherit them. |
| `ambiguous_device` | Multiple devices match. Non-interactive runs, `ask --json` and host planning do not prompt. Specify `--device` or `DEVICE`. |
| `device_busy` | A local run holds the device lock. Check background jobs and their reports. |
| `DEVICE_IN_USE` | Another Argent session holds the device. Release it from that session or select a different device. |
| `device_unavailable` or `wrong_device` | Check the running simulator's UDID. The panel path and device ID must come from the same session. |
| Probe passes but the runner returns `unsupported_device` | Check for `capabilities.automation: true` in the probe report. Discovery alone does not guarantee automation. |
| `wrong_foreground` or `target_not_found` | Check the app, starting page and language. On a trusted terminal, run `mva_run --mode inspect --app com.apple.Preferences --labels` to see actual labels. |
| `unsupported_local_command` | Spell out each step in the local grammar. Use `host` or `model` for a goal without a route. |
| `stale_target` or an `unknown` receipt | Check the device before trying again. A stale target changed. An unknown tap may already have taken effect. |

The CLI releases the selected device using the original session on exit. In `report.json`, `localLockReleased` tracks local lock removal. The `argentRelease` field is `released`, `not_held` (no claim for this session), `not_used` (no claim-taking tool called) or `failed`. A cleanup failure sets `released` to `false`. Check `cleanupError` alongside the task’s `reason`.

## Device support

| Target | What has been verified |
| --- | --- |
| iOS simulator | The Rust release passed both bundled scenarios and the local version-reading task on an iPhone 17 Pro simulator with iOS 26.5 in Simplified Chinese via the T3 Device panel. |
| Android | Verified Argent streaming, a conditional tap, long press, menu dismissal and return on a physical Android device. Use the Android serial. |
| Physical iPhone | USB streaming, inspection, natural-language actions, scenarios and suites are implemented. Verified discovery, numbered selection and probing with a USB iPhone. Streaming and actions passed loopback tests only. |
| HarmonyOS | Probe only. Tasks and scenarios are disabled. |

### Physical iPhone

Connect by USB, unlock the iPhone and trust the Mac. Install Xcode and FFmpeg and [configure the model](#one-sentence-tasks). The runner selects a single available device automatically. If prompted, choose the physical iPhone. Wireless connections and iPads are unsupported.

**Read-only observation**  Open the chat manually with `APP`, `MVA_STREAM_URL` and action grants unset. The first run builds Argent’s bundled capture helper if needed. macOS may request camera permission. The command below allows a full-screen image for localization and then region crops to be sent to the configured model. Trigger the reply after the start message.

```sh
"$MVA" ask --allow-screen "Watch for 20 seconds and check whether the reply streams smoothly and stays at the bottom"
```

**Inspect and operate**  Follow [Argent’s iPhone setup](https://docs.swmansion.com/argent/docs/features/physical-ios-devices/). Sign into Xcode, enable Developer Mode and trust the signed runner when prompted. These commands open or foreground Settings. The second command requires General (通用) to be visible in Simplified Chinese.

```sh
"$MVA" run --app com.apple.Preferences --mode inspect --labels
"$MVA" run --app com.apple.Preferences --task "打开通用" --live
```

For natural-language navigation, pass `--app <bundle-id> --allow-ui --allow-actions`. For suites, use `test ... --app <bundle-id> --live`. Verify selectors with `inspect` first. Argent 0.38.0 supplies a formatted XCTest snapshot. Controls and alert visibility can differ from the simulator.

**Server and signing**  The CLI respects `ARGENT_TOOLS_URL`, `argent link` and cloud settings. Otherwise it reuses a local loopback server started with `argent server start`, including its authentication. If several are running, the CLI returns `ambiguous_argent_server`. Select one with `ARGENT_TOOLS_URL` and its `ARGENT_AUTH_TOKEN`.

Without a manual server, the bundled Argent can start one. On Macs with multiple signing teams, put `ARGENT_IOS_TEAM_ID=YOURTEAMID` in `~/.argent/mobile-visual-agent.env` using your ten-character team ID. Only this key is read. The shell variable takes priority. If you set `ARGENT_HOME_DIR`, place the file there. Running servers keep their original signing environment. To change teams, wait for active tasks to finish, run `argent server stop` from the installation that started the server, then restart with the correct `ARGENT_IOS_TEAM_ID`.

Capture selects a screen by device name. Rename or disconnect duplicate phones. Static screens may send no frames. Reports keep actual sample gaps and return `review` when evidence is insufficient. Fixed scenarios cannot use `--live` and `--video` together on an iPhone. Continuous observation supports `MVA_VIDEO=1` to record a region from the same feed.

The [verification notes](VERIFICATION.md) distinguish simulator runs from loopback tests of the SDK, host and model protocols. Physical-device streaming and actions, live remote inference, cloud devices and other locales remain unverified.

## More guides

[Add your own app](REFERENCE.md#add-your-own-app) · [Capture and video](REFERENCE.md#capture-and-video) · [Background runs and multiple devices](REFERENCE.md#background-runs-and-multiple-devices) · [Node.js integration](REFERENCE.md#nodejs-integration) · [Runtime and drivers](REFERENCE.md#runtime-and-drivers)
