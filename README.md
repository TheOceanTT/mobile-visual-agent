# Mobile Visual Agent

**English** · [简体中文](README.zh-CN.md)

Run a task from your computer to tap controls, read text and navigate back on a test device. For repeatable checks, run a scenario that catches brief UI reversals even when the last frame looks right. No changes to the app are required.

**Try reading the iOS version first.** This illustration follows the Simplified Chinese Settings app. Orange dots show taps, green outlines mark the targets, and the runner goes back twice after reading the version.

![Tap General in Settings, open About, read iOS 26.5 and return to the Settings home screen](docs/images/settings-walkthrough.svg)

[Quick start](#quick-start) · [Let AI choose the steps](#natural-language-tasks) · [Run a regression test](#e2e-tests) · [Troubleshooting](#troubleshooting) · [Device support](#device-support)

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

**No device available?** Run `node --test test/cli.test.mjs`. Four integration tests drive the Rust CLI against local stand-ins for the device and model services. They exercise taps, screenshots, reports and cancellation using synthetic images. Look for `pass 4` and `fail 0`. No API key is needed.

### 2. Choose a device

Open Simulator on your Mac and start an iPhone simulator set to Simplified Chinese. Open **Settings** at the top level with **通用** (General) visible. Choose **one** of the following connections.

**Regular terminal with Argent.** The npm install above includes the Argent client. List devices and copy the `udid` of the running iOS simulator. If it is missing, check the [Argent prerequisites](https://docs.swmansion.com/argent/docs/fundamentals/installation/).

```sh
./node_modules/.bin/argent run list-devices --json
```

Replace the placeholder with that UDID. The shell function below sends the rest of this guide's device commands to that simulator.

```sh
DEVICE='replace-with-your-simulator-udid'
mva_run() {
  "$MVA" run --device "$DEVICE" "$@"
}
```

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

## E2E tests

Use `--case` to repeat the same checks before each release. Open the Settings home screen, then run this scenario. **It checks navigation and visual changes, without reading the iOS version.**

```sh
mva_run --case examples/settings.ios.json
```

| Included scenario | Start here | What it checks |
| --- | --- | --- |
| [Settings](examples/settings.ios.json) | Settings home with General visible | Open General, verify About and Back, then return home |
| [Files](examples/files.ios.json) | Chinese Files with 最近项目 (Recents) selected | Switch to 浏览 (Browse) and back, checking both transitions for reversals |

For the second example, open Files first, then run `mva_run --case examples/files.ios.json`. Panel users should open the app in the same bound session.

**To test your app**, open the target page and set `APP` to its bundle ID or package name. Run `mva_run --mode inspect --app "$APP"` for control IDs, then follow the [custom scenario example](docs/REFERENCE.md#add-your-own-app). Scenarios support taps and assertions on identifiable controls in one app. Swipes, text entry and cross-app flows are not supported.

## Visual checks

Imagine Browse briefly loses its selection, then looks correct again. A final-state assertion alone would miss it. Add `"watch": true` to a tap in a fixed scenario to check the transition. A plain `--task` does not perform this check.

![Both runs end selected. A single unselected sample at 900 ms fails the second run.](docs/images/watch.svg)

In this [synthetic test](src/visual.rs), the folders represent samples taken 100 ms apart. Both rows end with a selected tab. In the second row, the outline at 900 ms marks the one sample that returned to the old state and failed the test.

For a watched tap, the runtime samples screenshots and compares the original target region with its appearance before and after the action. The two-second window starts at the first sample matching the final appearance.

- **Fail** if a sample returns to the original appearance or the UI assertions fail.
- **Review** if the transition is ambiguous, coverage is too short, or sampling gaps, delivery gaps or decoding lag exceed 250 ms.
- **Pass** when the assertions hold and the samples cover the window without a detected reversal.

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

Keep secrets in environment variables. UI labels, readings, crops and screenshots can contain private data. Task reports omit raw task text, readings and full screens. For fixed tests, `--evidence` saves sampled crops. Device tools and model services have their own retention policies.

## Troubleshooting

| Symptom | First check |
| --- | --- |
| `mva_run` or another command is missing | Return to the repository root and define `MVA`, `DEVICE` and the step 2 function again in this shell. New terminals do not inherit them. |
| `device_unavailable` or `wrong_device` | Check the running simulator's UDID. The panel path and device ID must come from the same session. |
| Probe passes but the runner returns `unsupported_device` | Check for `capabilities.automation: true` in the probe report. Discovery alone does not guarantee automation. |
| `wrong_foreground` or `target_not_found` | Check the app, starting page and language. On a trusted terminal, run `mva_run --mode inspect --app com.apple.Preferences --labels` to see actual labels. |
| `unsupported_local_command` | Spell out each step in the local grammar. Use `host` or `model` for a goal without a route. |
| `stale_target` or an `unknown` receipt | Check the device before trying again. A stale target changed. An unknown tap may already have taken effect. |

## Device support

| Target | What has been verified |
| --- | --- |
| iOS simulator | The Rust release passed both bundled scenarios and the local version-reading task on an iPhone 17 Pro simulator with iOS 26.5 in Simplified Chinese via the T3 Device panel. |
| Android | The Argent driver accepts an Android serial for automation. Device execution is unverified. |
| Physical iOS devices and HarmonyOS | The default driver can probe devices listed by Argent. Its task and scenario execution is disabled for these targets. |

The [verification notes](VERIFICATION.md) distinguish simulator runs from loopback tests of the SDK, host and model protocols. Physical devices, direct Argent device runs, live remote inference, cloud devices and other locales remain unverified.

## More guides

[Add your own app](docs/REFERENCE.md#add-your-own-app) · [Capture and video](docs/REFERENCE.md#capture-and-video) · [Background runs and multiple devices](docs/REFERENCE.md#background-runs-and-multiple-devices) · [Node.js integration](docs/REFERENCE.md#nodejs-integration) · [Runtime and drivers](docs/REFERENCE.md#runtime-and-drivers)

## License

Source is available under [MIT + NO CLAUDE (MITNC-1.0)](LICENSE). Section 2 excludes Anthropic and the related parties and systems it defines. [Third-party components](THIRD_PARTY.md) retain their own terms, including separate restrictions on certain Argent binaries.
