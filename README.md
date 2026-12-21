![Mobile Visual Agent](docs/images/cover.svg)

<p align="center"><strong>English</strong> · <a href="README.zh-CN.md">简体中文</a></p>

Give your phone a task in plain language or write a repeatable end-to-end test. On your computer, the Rust runtime uses [Argent](https://github.com/software-mansion/argent) to inspect controls, tap them and sample the screen. No app changes are required. Local commands and fixed tests work without a model key.

**Can a test catch a tab that flickers back?** In the [Files example](examples/files.ios.json), the runtime taps **Browse** and checks that it becomes selected. It also watches the tab for two seconds. If a sample shows the old appearance returning, the test fails even when the final screen looks correct.

[Quick start](#quick-start) · [Natural-language tasks](#natural-language-tasks) · [E2E tests](#e2e-tests) · [Visual checks](#visual-checks) · [Reports and CI](#reports-and-ci)

<details>
<summary>What runs in Rust and what needs Node.js?</summary>

Rust handles the [CLI and device locks](src/main.rs), [natural-language tasks](src/task.rs), [model and host decisions](src/planner.rs), [scenarios](src/scenario.rs), [visual analysis](src/visual.rs) and [multi-device scheduling](src/matrix.rs). It decodes and compares samples locally, so the model does not need to process a video stream.

For device operations, Rust starts a [Node.js adapter](src/bridge.mjs) that calls the [Argent SDK or T3 Device panel](src/drivers.mjs). The two local processes exchange UI trees and PNG data over standard I/O. Help, scenario validation and Rust unit tests run without npm dependencies.

</details>

## Quick start

Install rustup. The project pins Rust 1.94.1 in [rust-toolchain.toml](rust-toolchain.toml). These commands build the runner and validate both examples without a device or app build.

```sh
git clone https://github.com/TheOceanTT/mobile-visual-agent.git
cd mobile-visual-agent
cargo build --release --locked
cargo test --locked
./target/release/mobile-visual-agent validate --case examples/settings.ios.json
./target/release/mobile-visual-agent validate --case examples/files.ios.json
```

Each example should print `{"steps":3,"valid":true}`. Validation checks the file format. Only a device run can confirm that the selectors match.

For device commands and integration tests, install Node.js 24.x (24.15 or later) and npm, then run the following from the repository root.

```sh
npm ci --ignore-scripts --no-audit --no-fund
npm test
```

The existing `node cli.mjs`, `node matrix.mjs` and [Node.js API](index.mjs) use the same Rust release binary. Rebuild with `cargo build --release --locked` after changing Rust code. Keep the checkout in place. The device adapter and report directory are resolved relative to the build-time project root. Copying the executable alone is insufficient for device runs.

### First device run

Use an authorized test device with the app installed and any sign-in complete. Set up [Argent](https://docs.swmansion.com/argent/docs/fundamentals/installation/) for your platform. For this example, start an iOS simulator and open **Settings** at the top level with **General** visible. Replace the placeholder with its UDID.

```sh
export DEVICE='your-simulator-udid'
./target/release/mobile-visual-agent run --device "$DEVICE" --mode probe
./target/release/mobile-visual-agent run --device "$DEVICE" --mode inspect --app com.apple.Preferences
./target/release/mobile-visual-agent run --device "$DEVICE" --case examples/settings.ios.json
```

`probe` checks device discovery. Check `capabilities.automation` in its report before running tasks. `inspect` prints available selectors. The test opens **General**, checks for **About** and the back button, then returns to Settings. The final CLI line includes `status` and the report path in `file`.

| Target | What has been verified |
| --- | --- |
| iOS simulator | The Rust release passed both bundled scenarios and the local version-reading task on an iPhone 17 Pro simulator with iOS 26.5 in Simplified Chinese via the T3 Device panel. |
| Android | The Argent driver accepts an Android serial for automation. Device execution is unverified. |
| Physical iOS devices and HarmonyOS | The default driver can probe devices listed by Argent. Its task and scenario execution is disabled for these targets. |

The [verification notes](VERIFICATION.md) distinguish simulator runs from loopback tests of the SDK, host and model protocols. Physical devices, direct Argent device runs, live remote inference, cloud devices and other locales remain unverified.

<details>
<summary>Using the optional T3 Device panel</summary>

Open the target app in the bound session first. Set `PANEL` to the absolute path of its `agent-device` command. Add the panel option to each device command.

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --panel "$PANEL" --case examples/settings.ios.json
```

Batch capture requires a local iOS simulator, Runner screenshots, batch support and a shared directory that can be read as frames arrive.

</details>

## Natural-language tasks

Use `--task` for a one-off request. No JSON file is needed. The default parser understands a small **Chinese command grammar**. This example means “Open General, go to About, read the iOS version, then go back twice.” Start on the Chinese Settings home screen.

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --app com.apple.Preferences --open \
  --task '打开通用，进入关于本机，读取 iOS 版本，返回两次' --expect 通用
```

`--open` launches the app and may restore its previous page. `--expect` independently checks for an exact label or ID on the final screen. Read values appear in `readings` in the terminal.

| Planner | When to use it | What leaves the runtime |
| --- | --- | --- |
| `local` (default) | You know the sequence. Use Chinese verbs such as 打开 (open), 读取 (read) and 返回 (back) with full labels or IDs. | No model request. |
| `--planner model --allow-ui` | Give a goal to a Chat Completions compatible model. | Task, candidate controls, selection state and action history. Full screenshots require `--allow-screen` and an image-capable model. |
| `--planner host --allow-ui` | An existing assistant manages the CLI process. | Observations and decisions pass over standard output and input. A standalone terminal will wait for the host. |

For an English goal, configure `VISION_URL` with the full HTTPS endpoint (HTTP is allowed on loopback), `VISION_MODEL` and optionally `VISION_TOKEN` in the environment. This example assumes English Settings and a model that understands the request.

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --app com.apple.Preferences \
  --planner model --allow-ui \
  --task 'Open General, read the iOS version in About, then return to Settings.' \
  --expect General
```

Each turn uses current control references. While a decision is pending, the runtime samples tappable regions. It rejects a tap if it observed the target change, even if the target later looked the same. It rechecks the foreground app and target before acting. A tap with an unknown outcome is never retried automatically.

Tasks run in the foreground for up to 16 turns, 45 seconds per decision and 120 seconds overall. They support navigation, reading and waiting. Use a fixed test for the two-second visual check. The [task guide](TASKS.md) covers the host protocol and Node.js API in Chinese.

## E2E tests

A scenario binds one app to a sequence of checks and taps. Open the app at the specified starting point before running the test.

| Example | Starting point | Checks |
| --- | --- | --- |
| [Settings](examples/settings.ios.json) | Settings home with General visible | Open General, verify About and Back, return home. |
| [Files](examples/files.ios.json) | Chinese Files with 最近项目 (Recents) selected | Switch to 浏览 (Browse) and back. Watch both transitions. |

### Add your own app

Set `APP` to the bundle ID or package name. On a trusted terminal, add `--labels` to display visible text. Prefer stable IDs, including the package prefix for Android resource IDs when present.

```sh
./target/release/mobile-visual-agent run --device "$DEVICE" --mode inspect --app "$APP"
```

Save a file such as `gallery.json` using your app's actual selectors. This example uses fictional IDs.

```json
{
  "version": 1,
  "name": "Switch to list view",
  "app": "org.example.gallery",
  "steps": [
    { "expect": [{ "id": "gallery.root" }] },
    {
      "tap": { "id": "gallery.list" },
      "instruction": "Select list view",
      "watch": true,
      "expect": [{ "id": "gallery.list", "selected": true }]
    }
  ]
}
```

```sh
./target/release/mobile-visual-agent validate --case gallery.json
./target/release/mobile-visual-agent run --device "$DEVICE" --case gallery.json
```

| Field | Contract |
| --- | --- |
| `app` | Must match the foreground app. An alert or truncated UI tree interrupts execution. |
| `expect` | Required on every step. All selectors must match uniquely within about eight seconds. Use `id` or `label`, optionally with `kind` and `selected`. All supplied fields must match. |
| `tap` | Omit for an assertion-only step. An ambiguous, disabled, out-of-bounds or changed target blocks the tap. |
| `watch` | Optional on a tap. Tracks the original target rectangle. Best for a visible change in a stable location. |
| `instruction` | Optional on a tap. Describes the step to the visual model. Defaults to the tap selector. |

The default `hybrid` mode checks controls and images locally. With `--mode agent --allow-crops`, a vision model receives the target crop and instruction. It can approve or refuse the proposed tap. The scenario still controls the steps and pass criteria.

Tasks and JSON scenarios require identifiable controls in one app. They do not support arbitrary coordinates, swipes, typing or cross-app flows. Review inputs before running them. Button filters cannot prevent every side effect.

## Visual checks

![Both runs end selected. A single unselected sample at 900 ms fails the second run.](docs/images/watch.svg)

In this [synthetic test](src/visual.rs), the folders represent samples taken 100 ms apart. Both rows end with a selected tab. In the second row, the outline at 900 ms marks the one sample that returned to the old state and failed the test.

For a watched tap, the runtime samples screenshots and compares the original target region with its appearance before and after the action. The two-second window starts at the first sample matching the final appearance.

- **Fail** if a sample returns to the original appearance or the UI assertions fail.
- **Review** if the transition is ambiguous, coverage is too short, or sampling gaps, delivery gaps or decoding lag exceed 250 ms.
- **Pass** when the assertions hold and the samples cover the window without a detected reversal.

In the [Rust simulator run](VERIFICATION.md), each watched step produced 17–20 samples in two seconds. Events between samples can be missed. Animations, overlays and moving layouts can make a result inconclusive.

<details>
<summary>Frame sources, thresholds and optional video</summary>

Argent requests successive screenshots after a tap. The panel batches a tap with 24 captures and reads each file as it arrives. Timestamps reflect SDK responses or local file writes. They do not measure display refresh. The initial and final regions must differ by at least 2% of pixels. A difference of 24 or more in any RGB channel counts as a changed pixel. These thresholds have not been calibrated across devices.

Use `--video` with FFmpeg installed and a recording-capable driver to independently check video timestamps on watched steps. A reversal from either source fails the step. A video sampling gap alone does not override a complete live result.

</details>

## Reports and CI

Each run writes `.runs/<id>/report.json`. Use the exit code in CI.

| Exit | Status | Meaning |
| --- | --- | --- |
| 0 | `pass` | Checks passed. |
| 1 | `fail` | An assertion failed or a visual reversal was detected. |
| 2 | `review` | The evidence was inconclusive. Inspect the step before accepting it. |
| 3 | `error` | Execution failed. Check the reason and device state. |
| 4 | `stopped` | A stop was requested. |

Keep secrets in environment variables. UI labels, readings, crops and screenshots can contain private data. Task reports omit raw task text, readings and full screens. For fixed tests, `--evidence` saves sampled crops. Device tools and model services have their own retention policies.

- **Background tests** — Replace `run` with `submit` for a fixed scenario. Use `./target/release/mobile-visual-agent status "$RUN_ID"` or `./target/release/mobile-visual-agent stop "$RUN_ID"`. Stopping cannot undo an action. Inspect the device if the receipt is unknown.
- **Multiple devices** — Run `./target/release/mobile-visual-agent matrix "$MATRIX_FILE"` with a copy of the [matrix template](matrix.example.json). Replace device IDs and configure the named HTTPS endpoint and token variables. Each row runs in its own process on a distinct device. The template probes only. Set `mode` to `hybrid` and provide a `case` path relative to the working directory to run tests.
- **Argent replay** — `./target/release/mobile-visual-agent run --device "$DEVICE" --mode replay --file "$REVIEWED_FLOW"` checks and executes a reviewed YAML flow directly through Argent. The JSON runtime's checks do not apply.

<details>
<summary>Node.js integration</summary>

Import from [index.mjs](index.mjs). Set `CASE_FILE` and `DEVICE` before running this ES module from the repository root.

```js
import { readFile } from 'node:fs/promises'
import { argent, runScenario } from './index.mjs'

const scenario = JSON.parse(await readFile(process.env.CASE_FILE, 'utf8'))
const driver = argent(process.env.DEVICE)
const result = await runScenario(scenario, { driver })
console.log(result.status)
```

Library callers manage exclusive device access and artifact directories. A custom driver supplies `tree(signal)`, `capture(signal)` and `tap(frame, signal, ref)` for normalized nodes, PNG bytes and tap confirmation. Use normalized screen coordinates for `x`, `y`, `width` and `height`. Throw on failure.

</details>

## License

Source is available under [MIT + NO CLAUDE (MITNC-1.0)](LICENSE). Section 2 excludes Anthropic and the related parties and systems it defines. [Third-party components](THIRD_PARTY.md) retain their own terms, including separate restrictions on certain Argent binaries.
