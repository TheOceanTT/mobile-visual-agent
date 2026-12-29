# Third-party components

This repository contains source code and Cargo and npm lockfiles. It does not ship device binaries, preinstalled dependencies, model weights or access credentials. Install dependencies from their publishers with `cargo build --release --locked` and `npm ci --ignore-scripts`.

The [Rust manifest](Cargo.toml) lists the runtime dependencies, including Tokio, serde, reqwest, image and clap. The suite reader uses [calamine](https://crates.io/crates/calamine) for Excel and [csv](https://crates.io/crates/csv) for CSV input. [Cargo.lock](Cargo.lock) pins the complete dependency graph. Use `cargo metadata --locked --format-version 1` to inspect individual packages and license metadata.

| Component | Purpose | Terms |
| --- | --- | --- |
| [SkyPhone](https://github.com/qybaihe/skyphone/tree/84045f605005d7989a3eb743db13cca3475582f2) | Optional Rust ADB and scrcpy transport | MIT |
| [scrcpy](https://github.com/Genymobile/scrcpy) | Android device server, fetched separately on first use | Apache-2.0 |
| [OpenH264](https://github.com/cisco/openh264) | H.264 decoding via the Rust openh264 crate with a native codec | BSD-2-Clause, see upstream codec terms |
| [WebDriverAgent](https://github.com/appium/WebDriverAgent) | Independently installed XCTest server | BSD-3-Clause |
| [@swmansion/argent](https://github.com/software-mansion/argent#license) 0.38.0 | Device SDK and test replay | Apache-2.0 for source, separate proprietary terms for specific binaries. See the additional terms in the installed package's LICENSE. |
| [pngjs](https://github.com/pngjs/pngjs/blob/main/LICENSE) 7.0.0 | Node.js model callbacks and test fixtures | MIT |
| [argent-cloud](https://www.npmjs.com/package/argent-cloud) 1.9.2 and its platform packages | Transitive dependency of Argent | Proprietary. See LICENSE in the installed package. Installing the dependency does not require using a cloud session. |

Use the upstream installers. Do not redistribute Argent device executables, dynamic libraries or Argent Cloud binaries as part of a release, container image or dependency cache without separate authorization. Review the exact version's terms before distributing bundled software.

The T3 Device panel and its bound agent-device runner are optional external tools. Legacy stream decoding and recorded video analysis call a separately installed [FFmpeg](https://ffmpeg.org/legal.html) executable. The local command parser does not call an AI service. Host and remote model modes rely on the user’s chosen provider and its data-handling terms.

Use only authorized test devices. Never commit recordings, task reports, local configuration, account data or service credentials. Keep model endpoints, worker configuration and scenarios under your control. In particular, review actions and destinations before running third-party input.
