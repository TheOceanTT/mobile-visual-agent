# Reference

[Back to the quick start](../README.md) · [简体中文](REFERENCE.zh-CN.md)

Run these commands from the repository root. Follow the quick start to install dependencies and set `DEVICE`. Add `--panel "$PANEL"` to device commands for a bound T3 session. YAML replay requires Argent.

## Add your own app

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
| `expect` | Required on every step. Match each selector using `id`, `label` or `contains`, optionally with `kind`, `selected`, `within` and `nth`. |
| `tap` / `longPress` | Tap or hold for 800 ms. Use at most one action per step. Omit actions for assertions. |
| `watch` | Use `true` for the original action region or an object for a separate target. |
| `instruction` | Optional on a tap. Describes the step to the visual model. Defaults to the tap selector. |

The default `hybrid` mode checks controls and images locally. With `--mode agent --allow-crops`, a vision model receives the target crop and instruction. It can approve or refuse the proposed tap. The scenario still controls the steps and pass criteria.

From the second scenario step onward, the runner allows up to one second for transitions before locking the action target. Screenshots must match twice in both bounds and pixels. Live streams require stable bounds and at least 90 ms without significant local changes. An idle iPhone can stop sending frames. A different target, a settle timeout or a change after locking causes `stale_target`. Actions are never resent.

### Linked content checks

[Long press and check a message](../examples/linked-content.json) demonstrates the full sequence. Replace the sample app, IDs and labels. Add a sibling `expect` to each action below.

```json
[
  { "scroll": { "target": { "id": "feed" }, "direction": "down" } },
  { "swipe": { "target": { "id": "card" }, "direction": "left" } },
  { "type": { "target": { "id": "query" }, "text": "Hello" } }
]
```

- `contains` is a case-sensitive label substring. `within` requires full geometric containment in a unique rectangle, excluding the container itself. `nth` is one-based in tree order. Ambiguous matches without an ordinal stop the run.
- Directions are finger motion (`up/down/left/right`). Swipe uses momentum, scroll eases to a stop. Focus a normal editable field before typing. The driver must report focus. No clearing, Enter, sending, password fields or secret placeholders. Use test data.
- Use a `watch.target` selector that remains identifiable throughout the action. In screenshot mode, the runner locates the region after dispatch. When at least 2% of pixels change between consecutive crops, it checks the bounds again and recrops that frame. Two tree reads verify the final state. Live streams update bounds periodically. Both modes resize crops for comparison. Missing, unstable or ambiguous targets interrupt execution. A change is required by default. Use `expect: "restored"` to compare with the initial crop for that selector. Optional `text` requires an exact label or value in addition to the visual check. Insufficient sampling requires review. No translation quality scoring is included.
- Use Argent with default scenarios or natural-language tasks. T3 panel and scenario `--mode agent` support tap only. Linked checks use screenshots or `--live`, not `--video`. Only enable `--evidence` for non-sensitive crops. Custom Node drivers implement `perform(operation, frame, signal, ref)` for new actions.

## Capture and video

### Continuous capture

Use one source for foreground tasks or scenarios, or submitted scenarios. These examples use the [user guide’s `mva_run` function](GUIDE.md#quick-start). Install FFmpeg and use the full screen of the selected device in the same orientation as its UI tree.

```sh
mva_run --live --case examples/settings.ios.json
mva_run --stream-url http://127.0.0.1:9100/ --case examples/settings.ios.json
mva_run --stream-url tcp://127.0.0.1:1234 --app "$APP" --task '打开详情' --expect 详情
```

- **[Physical iPhone](GUIDE.md#physical-iphone)**. Use Argent’s bundled AVFoundation helper over loopback MJPEG. The `stream.onChange` flag indicates that a static screen can stop sending frames.
- **iOS simulator and Android**. After device discovery, `--live` uses `ARGENT_TOOLS_URL` or the installed `argent server status --json`. It checks the device ID returned by Argent 0.38.0's internal `/preview/simulator-server/{id}` endpoint before connecting. This endpoint can change on upgrade. It cannot be combined with `--panel`.
- **MJPEG**. Provide multipart JPEG over HTTP, for example a running [WebDriverAgent MJPEG server](https://github.com/appium/WebDriverAgent/blob/master/WebDriverAgentLib/Utilities/FBMjpegServer.m). WDA produces the JPEGs. The runtime opens one connection.
- **H.264**. Provide raw Annex B over TCP. Follow the [scrcpy standalone server guide](https://github.com/Genymobile/scrcpy/blob/master/doc/develop.md#standalone-server) for the matching server version. Use `tunnel_forward=true audio=false control=false raw_stream=true video_codec=h264` and forward the video socket locally. Each run needs a server accepting a new connection.
- **Explicit URLs**. `--stream-url` accepts loopback addresses without credentials, query strings or fragments. You supply the service, port forwarding and device match. Actions still require a supported device driver.

FFmpeg delivers frames in order, scaled to at most 640 pixels wide without frame interpolation. The first frame and frames differing from the previous visual keyframe by at least 2% of pixels become keyframes. Candidate regions are compared to the decision baseline on every frame. A single pixel changing by 24 or more in any RGB channel invalidates the affected tap. The action worker checks again at dispatch and allows only one outstanding tap per device.

Reports include the latest eight keyframe numbers and relative times in `stream.recentKeyframes`, the frame count during inference in `steps[].monitored`, and per-frame sequence numbers, timing and regional differences in `steps[].live` for watched taps. `steps[].ackSourceSeq` records the latest frame number at tap acknowledgment. Timing is local to the decoder. Upstream frame loss cannot be ruled out. Only `--evidence` saves crops.

The first frame must arrive within six seconds. A one-second pause after that gives `stream_stalled`, including sources that pause on static screens. Disconnection, a change in decoded dimensions or falling more than eight frames behind stop the run with `stream_disconnected`, `stream_geometry_changed` or `stream_buffer_overrun`. The runtime never substitutes screenshots or resends a dispatched action.

### Default screenshots and independent recordings

Argent requests successive screenshots after a tap. The panel batches a tap with 24 captures and reads each file as it arrives. Timestamps reflect SDK responses or local file writes. They do not measure display refresh. The initial and final regions must differ by at least 2% of pixels. A difference of 24 or more in any RGB channel counts as a changed pixel. These thresholds have not been calibrated across devices.

Use `--video` with FFmpeg installed and a recording-capable driver to independently check video timestamps on watched steps. A reversal from either source fails the step. A video sampling gap alone does not override a complete live result.

## Background runs and multiple devices

- **Background tests** — Replace `run` with `submit` for a fixed scenario. Use `./target/release/mobile-visual-agent status "$RUN_ID"` or `./target/release/mobile-visual-agent stop "$RUN_ID"`. Stopping cannot undo an action. Inspect the device if the receipt is unknown.
- **Multiple devices** — Run `./target/release/mobile-visual-agent matrix "$MATRIX_FILE"` with a copy of the [matrix template](../examples/matrix.example.json). Replace device IDs and configure the named HTTPS endpoint and token variables. Each row runs in its own process on a distinct device. The template probes only. Set `mode` to `hybrid` and provide a `case` path relative to the working directory to run tests.
- **Argent replay** — `./target/release/mobile-visual-agent run --device "$DEVICE" --mode replay --file "$REVIEWED_FLOW"` checks and executes a reviewed YAML flow directly through Argent. The JSON runtime's checks do not apply.

## Node.js integration

Import from [index.mjs](../index.mjs). Set `CASE_FILE` and `DEVICE` before running this ES module from the repository root.

```js
import { readFile } from 'node:fs/promises'
import { argent, runScenario } from './index.mjs'

const scenario = JSON.parse(await readFile(process.env.CASE_FILE, 'utf8'))
const driver = argent(process.env.DEVICE)
const result = await runScenario(scenario, { driver })
console.log(result.status)
```

Library callers manage exclusive device access and artifact directories. A custom driver supplies `tree(signal)`, `capture(signal)` and `tap(frame, signal, ref)` for normalized nodes, PNG bytes and tap confirmation. Use normalized screen coordinates for `x`, `y`, `width` and `height`. Throw on failure.

The existing `node cli.mjs`, `node matrix.mjs` and [Node.js API](../index.mjs) use the same Rust release binary. Rebuild with `cargo build --release --locked` after changing Rust code. Keep the checkout in place. The device adapter and report directory are resolved relative to the build-time project root. Argent requires the Node.js adapter.

## Runtime and drivers

[Direct drivers](GUIDE.md#direct-drivers) use [Rust transports](../src/native/mod.rs). A [geometry snapshot](../src/native/geometry.rs) maps normalized regions to scrcpy pixels or WDA points. [Inference](../src/vision/inference.rs) proposes actions. The [runtime](../src/vision/runtime.rs) checks and verifies them. Replay bypasses inference.

| Responsibility | Source |
| --- | --- |
| CLI and device locks | [`main.rs`](../src/main.rs) · [`runner.rs`](../src/runner.rs) |
| Tasks and model decisions | [`ask.rs`](../src/ask.rs) · [`task/mod.rs`](../src/task/mod.rs) · [`planner.rs`](../src/planner.rs) |
| Scenarios and selectors | [`scenario.rs`](../src/scenario.rs) · [`selector.rs`](../src/selector.rs) |
| Actions and linked checks | [`action/mod.rs`](../src/action/mod.rs) · [`action/tracking.rs`](../src/action/tracking.rs) |
| Streaming and visual analysis | [`live.rs`](../src/live.rs) · [`visual.rs`](../src/visual.rs) · [`observe/mod.rs`](../src/observe/mod.rs) |
| Device selection and transport | [`device.rs`](../src/device.rs) · [`driver/mod.rs`](../src/driver/mod.rs) · [`driver/bridge.mjs`](../src/driver/bridge.mjs) · [`driver/drivers.mjs`](../src/driver/drivers.mjs) |
| Suites and scheduling | [`suite/mod.rs`](../src/suite/mod.rs) · [`matrix.rs`](../src/matrix.rs) |
| Companion and shared styles | [`companion/`](../src/companion/) · [`ui/`](../src/ui/) |
| Run and suite pages | [`report/report.html`](../src/report/report.html) · [`suite/report.html`](../src/suite/report.html) |
| Reports and Node.js API | [`report/mod.rs`](../src/report/mod.rs) · [`library.rs`](../src/library.rs) |

Rust decodes and compares sampled frames locally. For Argent and panel operations, the Node.js adapter exchanges UI trees, images and actions with Rust over standard I/O and connects to Argent or the T3 Device panel. Help, scenario validation and Rust unit tests run without npm dependencies.

From the repository root, run `cargo test --locked` for the Rust core. After building the release binary and installing the npm dependencies, run `npm test` for the CLI, device adapters and Node.js API.
