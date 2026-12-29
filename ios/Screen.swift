import UIKit
import XCTest

struct Geometry: Codable, Equatable {
    let width: Int
    let height: Int
    let rotation: Int

    func point(_ position: [Int]?) throws -> CGVector {
        guard let position, position.count == 2,
              (0..<width).contains(position[0]), (0..<height).contains(position[1]) else {
            throw RunnerError.bounds
        }
        return CGVector(dx: position[0], dy: position[1])
    }
}

@MainActor
final class Screen {
    private let app: XCUIApplication
    let geometry: Geometry

    init(bundleID: String) throws {
        let application = XCUIApplication(bundleIdentifier: bundleID)
        // XCTest 异步订阅应用状态，只在首次绑定时等待前台事件，动作前仍须立即校验。
        guard application.wait(for: .runningForeground, timeout: 2) else { throw RunnerError.foreground }
        geometry = try Self.measure(application)
        app = application
    }

    private static func rotation(for size: CGSize) throws -> Int {
        switch XCUIDevice.shared.orientation {
        case .portrait: return 0
        case .landscapeRight: return 1
        case .portraitUpsideDown: return 2
        case .landscapeLeft: return 3
        case .unknown, .faceUp, .faceDown:
            // 模拟器可能没有姿态传感器。竖屏 iPhone 以应用窗口左上角为原点，横屏方向不明则拒绝。
            guard size.height > size.width else { throw RunnerError.orientation }
            return 0
        @unknown default: throw RunnerError.orientation
        }
    }

    private static func measure(_ app: XCUIApplication) throws -> Geometry {
        guard app.state == .runningForeground else { throw RunnerError.foreground }
        let rect = app.frame
        let angle = try rotation(for: rect.size)
        guard rect.origin == .zero, rect.width > 1, rect.height > 1,
              (rect.width > rect.height) == (angle % 2 == 1) else { throw RunnerError.geometry }
        return Geometry(width: Int(rect.width), height: Int(rect.height), rotation: angle)
    }

    func check() throws {
        guard try Self.measure(app) == geometry else { throw RunnerError.geometry }
    }

    func perform(_ command: Command) throws {
        try check()
        let origin = app.coordinate(withNormalizedOffset: .zero)
        let start = origin.withOffset(try geometry.point(command.start))
        switch command.operation {
        case "tap": start.tap()
        case "hold": start.press(forDuration: 0.8)
        case "swipe":
            let end = origin.withOffset(try geometry.point(command.end))
            start.press(forDuration: 0.05, thenDragTo: end)
        default: throw RunnerError.protocolError
        }
    }

    func frame() throws -> Data {
        guard app.state == .runningForeground else { throw RunnerError.foreground }
        let image = XCUIScreen.main.screenshot().image
        guard app.state == .runningForeground else { throw RunnerError.foreground }
        guard try Self.rotation(for: image.size) == geometry.rotation else { throw RunnerError.geometry }
        let width = min(640, image.size.width * image.scale)
        let height = (image.size.height * width / image.size.width).rounded()
        let size = CGSize(width: width, height: height)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = true
        let renderer = UIGraphicsImageRenderer(size: size, format: format)
        return renderer.jpegData(withCompressionQuality: 0.85) { _ in
            image.draw(in: CGRect(origin: .zero, size: size))
        }
    }
}
