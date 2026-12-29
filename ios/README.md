# MVARunner

独立的 iPhone UI 测试包。设备端使用 Swift 6、XCTest 和 Network.framework。主机端的 Rust CLI 负责推理、审批、定位、回放和验收。无需 WDA、Appium、Argent、Node.js 或 FFmpeg，也不用改动被测应用。

## 准备

在 Mac 仓库根目录运行 `cargo build --release --locked`。需要 Xcode 和 xcsift。部署目标为 iOS 17+。启动前手动打开已安装的测试 App，保持它在前台。

- 模拟器和 Mac 共享本机端口。把下面的 `DEST` 换成已启动模拟器的目标。
- 真机需要开启开发者模式并信任 Mac。在 Xcode 的 MVARunner 测试目标设置自己的签名团队和唯一 Bundle ID。通过 USB 单独运行 `iproxy -u "$UDID" 8715:8715`，将 `DEST` 设为 `"platform=iOS,id=$UDID"`。端口只绑定到本机。真机签名与 USB 链路尚待验证。

## 启动一次会话

以下示例使用本机模拟器系统设置。将 `APP` 换成已授权测试的 Bundle ID。每次运行前重新执行此段，在同一个终端里选择下面的一种客户端。

```sh
export APP=com.apple.Preferences
export MVA_XCTEST_PORT=8715
export MVA_XCTEST_TOKEN="$(openssl rand -hex 32)"
DEST="platform=iOS Simulator,id=$SIMULATOR_UDID"
MVA=./target/release/mobile-visual-agent
(
  set -o pipefail
  export TEST_RUNNER_MVA_APP="$APP"
  export TEST_RUNNER_MVA_XCTEST_PORT="$MVA_XCTEST_PORT"
  export TEST_RUNNER_MVA_XCTEST_TOKEN="$MVA_XCTEST_TOKEN"
  xcodebuild -project ios/MVARunner.xcodeproj -scheme MVARunner \
    -derivedDataPath "$PWD/target/mva-ios" -destination "$DEST" \
    -collect-test-diagnostics never -parallel-testing-enabled NO \
    -only-testing:MVARunner/Runner/testServe test 2>&1 | \
    tee >(grep --line-buffered 'MVA XCTest ready') | xcsift -w
) &
```

看到 `MVA XCTest ready on loopback` 后，在 120 秒内连接。Runner 一次接受一个客户端，结束后释放端口。请勿用 curl 或端口扫描做就绪探测。会话密钥是临时凭据，不要提交或分享。Xcode 测试结果可能保留测试画面，务必在受控环境中运行。

### 只检查连接

```sh
cargo test --locked native::xctest::tests::runner_smoke -- --ignored
```

只在本机接收并解码三张画面，核对前台状态、尺寸、回执和关闭流程。不会执行手势，也不调用模型。

### 探索并录制

仅使用允许发送给模型的测试页面。设置 `GEMINI_API_KEY`，或参考[兼容模型配置](../docs/GUIDE.zh-CN.md#原生直连)。下面的示例要求已在简体中文设置首页。

```sh
"$MVA" live --driver xctest --app "$APP" --companion --allow-actions --allow-screen \
  '打开通用，打开关于本机'
```

在陪看页确认每个目标。通过后可保存包含局部画面的用例。

### 无模型回归

恢复起始页面，重启 Runner，将 `CASE` 设为已保存的用例路径。

```sh
"$MVA" run --driver xctest --app "$APP" --visual-case "$CASE" --allow-actions
```

## 接口和边界

- 只接受 IPv4 回环连接。握手同时校验一次性令牌和目标应用。Rust 使用端口选择设备，不传 `--device`。每个并行设备用不同端口。
- TCP 包头为大端 UInt32，最高位为 1 表示 JPEG，其余 31 位为负载长度。控制 JSON 上限 4096 字节。操作为 `open`、`status`、`tap`、`hold`、`swipe`、`close`。一次仅允许一个待确认操作。动作应答与画面断言分别记录。
- 设备端按 80 毫秒目标间隔调用公开的 XCUIScreen 截图接口，缩至最大宽度 640 像素后持续推送 JPEG。12.5 FPS 是调度上限，不保证实际帧率。XCTest 同步手势可能暂停采集，不能用这条链路判定单帧卡顿。
- 只使用全屏 iPhone 窗口。以应用原点和屏幕点执行手势，不遍历或上传控件树。XCTest 内部仍会解析应用窗口。设备姿态不可用时只接受竖屏窗口，无法确认横屏方向则停止。应用切走、尺寸变化、帧缓冲溢出或回执异常都停止测试，不补发手势。
