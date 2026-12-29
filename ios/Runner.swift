import XCTest

final class Runner: XCTestCase {
    @MainActor
    func testServe() async throws {
        continueAfterFailure = false
        let env = ProcessInfo.processInfo.environment
        guard let token = env["MVA_XCTEST_TOKEN"], (32...256).contains(token.utf8.count),
              let bundle = env["MVA_APP"], !bundle.isEmpty,
              let port = UInt16(env["MVA_XCTEST_PORT"] ?? "8715") else {
            throw RunnerError.configuration
        }
        let channel = try await Channel.accept(port: port)
        defer { channel.connection.cancel() }
        do {
            let request = try await channel.receive(timeout: 5)
            guard request.operation == "open", request.token == token, request.app == bundle else {
                throw RunnerError.unauthorized
            }
            let screen = try Screen(bundleID: bundle)
            try await channel.send(JSONEncoder().encode(screen.geometry))
            try await serve(channel, screen: screen)
        } catch let error as RunnerError {
            if channel.connection.state != .cancelled {
                try await channel.reply(["error": error.rawValue])
            }
            throw error
        }
    }

    @MainActor
    private func serve(_ channel: Channel, screen: Screen) async throws {
        let video = Task { @MainActor in
            do {
                while !Task.isCancelled {
                    let deadline = ContinuousClock.now + .milliseconds(80)
                    let frame = try autoreleasepool { try screen.frame() }
                    try await channel.send(frame, video: true)
                    try await Task.sleep(until: deadline, clock: .continuous)
                }
            } catch {
                guard !Task.isCancelled else { throw error }
                defer { channel.connection.cancel() }
                if let cause = error as? RunnerError {
                    try await channel.reply(["error": cause.rawValue])
                }
                throw error
            }
        }
        defer { video.cancel() }
        do {
            while true {
                let command = try await channel.receive(timeout: 130)
                switch command.operation {
                case "close":
                    video.cancel()
                    try await channel.reply(["ack": "close"])
                    return
                case "status": try screen.check()
                case "tap", "hold", "swipe": try screen.perform(command)
                default: throw RunnerError.protocolError
                }
                try await channel.reply(["ack": command.operation])
            }
        } catch {
            video.cancel()
            if case .failure(let cause) = await video.result, !(cause is CancellationError) {
                throw cause
            }
            throw error
        }
    }
}
