# Third-party components

This repository contains source code and an npm lockfile. It does not ship device binaries, preinstalled dependencies, model weights or access credentials. Install dependencies from their publishers with `npm ci --ignore-scripts`.

| Component | Purpose | Terms |
| --- | --- | --- |
| [@swmansion/argent](https://github.com/software-mansion/argent#license) 0.38.0 | Device SDK and test replay | Apache-2.0 for source, separate proprietary terms for specific binaries. See the additional terms in the installed package's LICENSE. |
| [pngjs](https://github.com/pngjs/pngjs/blob/main/LICENSE) 7.0.0 | PNG decoding, cropping and encoding | MIT |
| [argent-cloud](https://www.npmjs.com/package/argent-cloud) 1.9.2 and its platform packages | Transitive dependency of Argent | Proprietary. See LICENSE in the installed package. Installing the dependency does not require using a cloud session. |

Use the upstream installers. Do not redistribute Argent device executables, dynamic libraries or Argent Cloud binaries as part of a release, container image or dependency cache without separate authorization. Review the exact version's terms before distributing bundled software.

The T3 Device panel and its bound agent-device runner are optional external tools. Video analysis calls a separately installed [FFmpeg](https://ffmpeg.org/legal.html) executable. The local command parser does not call an AI service. Host and remote model modes rely on the user’s chosen provider and its data-handling terms.

Use only authorized test devices. Never commit recordings, task reports, local configuration, account data or service credentials. Keep model endpoints, worker configuration and scenarios under your control. In particular, review actions and destinations before running third-party input.
