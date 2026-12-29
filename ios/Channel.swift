import Foundation
import Network

enum RunnerError: String, Error {
    case configuration = "xctest_configuration"
    case protocolError = "xctest_protocol"
    case unauthorized = "xctest_unauthorized"
    case disconnected = "xctest_disconnected"
    case foreground = "wrong_foreground"
    case orientation = "unknown_orientation"
    case geometry = "geometry_changed"
    case bounds = "invalid_bounds"
    case encoding = "xctest_encoding"
}

struct Command: Decodable {
    let operation: String
    let token: String?
    let app: String?
    let start: [Int]?
    let end: [Int]?
}

struct Channel: Sendable {
    let connection: NWConnection

    static func accept(port: UInt16) async throws -> Channel {
        guard let port = NWEndpoint.Port(rawValue: port), port != .any else { throw RunnerError.configuration }
        let options = NWProtocolTCP.Options()
        options.noDelay = true
        let parameters = NWParameters(tls: nil, tcp: options)
        parameters.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: port)
        let listener = try NWListener(using: parameters)
        let (connections, sink) = AsyncThrowingStream<NWConnection, Error>.makeStream()
        let queue = DispatchQueue(label: "mva.channel")
        listener.newConnectionHandler = { client in
            sink.yield(client)
            sink.finish()
        }
        listener.stateUpdateHandler = { state in
            switch state {
            case .ready: print("MVA XCTest ready on loopback")
            case .failed(let error): sink.finish(throwing: error)
            default: break
            }
        }
        listener.start(queue: queue)
        defer { listener.cancel() }
        let deadline = Task {
            try await Task.sleep(for: .seconds(120))
            sink.finish(throwing: RunnerError.disconnected)
        }
        defer { deadline.cancel() }
        var iterator = connections.makeAsyncIterator()
        guard let client = try await iterator.next() else { throw RunnerError.disconnected }
        client.start(queue: queue)
        return Channel(connection: client)
    }

    func receive(timeout: Int) async throws -> Command {
        let deadline = Task {
            try await Task.sleep(for: .seconds(timeout))
            connection.cancel()
        }
        defer { deadline.cancel() }
        let header = try await read(4)
        let length = header.reduce(0) { ($0 << 8) | Int($1) }
        guard (1...4096).contains(length) else { throw RunnerError.protocolError }
        return try JSONDecoder().decode(Command.self, from: try await read(length))
    }

    private func read(_ count: Int) async throws -> Data {
        try await withCheckedThrowingContinuation { continuation in
            connection.receive(minimumIncompleteLength: count, maximumLength: count) { data, _, _, error in
                if let error {
                    continuation.resume(throwing: error)
                } else if let data, data.count == count {
                    continuation.resume(returning: data)
                } else {
                    continuation.resume(throwing: RunnerError.disconnected)
                }
            }
        }
    }

    // 高位区分 JPEG 和 JSON。一次提交完整包，避免画面和手势回执交错。
    func send(_ data: Data, video: Bool = false) async throws {
        guard (1...16_777_216).contains(data.count) else { throw RunnerError.encoding }
        let size = UInt32(data.count) | (video ? 0x8000_0000 : 0)
        var packet = withUnsafeBytes(of: size.bigEndian) { Data($0) }
        packet.append(data)
        try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
            connection.send(content: packet, completion: .contentProcessed { error in
                if let error {
                    continuation.resume(throwing: error)
                } else {
                    continuation.resume()
                }
            })
        }
    }

    func reply(_ object: [String: String]) async throws {
        try await send(JSONEncoder().encode(object))
    }
}
