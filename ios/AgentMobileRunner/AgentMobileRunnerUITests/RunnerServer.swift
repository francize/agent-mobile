import Foundation
import Network
import XCTest

final class RunnerServer {
    private let listener: NWListener
    private let queue = DispatchQueue(label: "com.francize.agent-mobile.runner.server")
    private let router: GestureRouter
    private let encoder = H264Encoder()
    private let authToken: String
    private let maximumConnections = 32
    private let authenticationTimeout: TimeInterval = 5
    private var connections: [ObjectIdentifier: NWConnection] = [:]
    private var authenticatedConnections: Set<ObjectIdentifier> = []
    private var streamingConnections: Set<ObjectIdentifier> = []
    private var frameSendsInFlight: Set<ObjectIdentifier> = []
    /// Read and written on the main queue.
    private var failure: Error?

    init(port: UInt16, authToken: String) throws {
        guard !authToken.isEmpty else {
            throw RunnerRouteError.invalidArguments("Runner authentication token is empty")
        }
        self.authToken = authToken
        router = GestureRouter(token: authToken)
        let webSocket = NWProtocolWebSocket.Options()
        webSocket.autoReplyPing = true
        let parameters = NWParameters.tcp
        parameters.defaultProtocolStack.applicationProtocols.insert(webSocket, at: 0)
        guard let endpointPort = NWEndpoint.Port(rawValue: port) else {
            throw RunnerRouteError.invalidArguments("invalid port")
        }
        listener = try NWListener(using: parameters, on: endpointPort)
        encoder.onFrame = { [weak self] frame in self?.broadcast(frame: frame) }
    }

    func start() {
        listener.newConnectionHandler = { [weak self] connection in
            self?.accept(connection)
        }
        listener.stateUpdateHandler = { [weak self] state in
            if case .failed(let error) = state {
                DispatchQueue.main.async { self?.failure = error }
            }
        }
        listener.start(queue: queue)
    }

    /// Ends only when nobody can reach the Runner, for example because an older one still has the port.
    func waitForConnections() throws {
        while true {
            if let failure { throw failure }
            RunLoop.current.run(until: Date(timeIntervalSinceNow: 1))
        }
    }

    private func accept(_ connection: NWConnection) {
        guard connections.count < maximumConnections else {
            connection.cancel()
            return
        }
        let identifier = ObjectIdentifier(connection)
        connections[identifier] = connection
        connection.stateUpdateHandler = { [weak self] state in
            if case .failed = state { self?.removeConnection(identifier) }
            if case .cancelled = state { self?.removeConnection(identifier) }
        }
        connection.start(queue: queue)
        queue.asyncAfter(deadline: .now() + authenticationTimeout) { [weak self, weak connection] in
            guard let self, let connection else { return }
            let identifier = ObjectIdentifier(connection)
            guard self.connections[identifier] != nil,
                  !self.authenticatedConnections.contains(identifier) else { return }
            self.removeConnection(identifier)
            connection.cancel()
        }
        receive(on: connection)
    }

    private func receive(on connection: NWConnection) {
        let identifier = ObjectIdentifier(connection)
        connection.receiveMessage { [weak self, weak connection] data, context, _, error in
            guard let self, let connection else { return }
            if let metadata = context?.protocolMetadata(
                definition: NWProtocolWebSocket.definition
            ) as? NWProtocolWebSocket.Metadata {
                switch metadata.opcode {
                case .text:
                    if let data { self.handleText(data, on: connection) }
                case .ping: self.sendText("ka", on: connection)
                case .close:
                    self.removeConnection(identifier)
                    connection.cancel()
                    return
                default: break
                }
            }
            if error == nil {
                self.receive(on: connection)
            } else {
                self.removeConnection(identifier)
                connection.cancel()
            }
        }
    }

    private func handleText(_ data: Data, on connection: NWConnection) {
        guard let text = String(data: data, encoding: .utf8) else { return }
        let identifier = ObjectIdentifier(connection)
        if !authenticatedConnections.contains(identifier) {
            guard text == "auth:\(authToken)" else {
                sendText("auth_failed", on: connection)
                removeConnection(identifier)
                connection.cancel()
                return
            }
            authenticatedConnections.insert(identifier)
            sendText("auth_ok", on: connection)
            return
        }
        switch text {
        case "start": startStreaming(on: connection)
        case "stop": stopStreaming(on: connection)
        case "request_keyframe": encoder.requestKeyframe()
        case "ka": sendText("ka", on: connection)
        default: handleJSONRPC(data, on: connection)
        }
    }

    private func startStreaming(on connection: NWConnection) {
        let inserted = streamingConnections.insert(ObjectIdentifier(connection)).inserted
        if inserted && streamingConnections.count == 1 { encoder.start() }
    }

    private func stopStreaming(on connection: NWConnection) {
        let identifier = ObjectIdentifier(connection)
        if streamingConnections.remove(identifier) != nil && streamingConnections.isEmpty {
            encoder.stop()
        }
    }

    private func removeConnection(_ identifier: ObjectIdentifier) {
        connections.removeValue(forKey: identifier)
        authenticatedConnections.remove(identifier)
        frameSendsInFlight.remove(identifier)
        if streamingConnections.remove(identifier) != nil && streamingConnections.isEmpty {
            encoder.stop()
        }
    }

    private func handleJSONRPC(_ data: Data, on connection: NWConnection) {
        let request: [String: Any]
        do {
            request = try JSONSerialization.jsonObject(with: data) as? [String: Any] ?? [:]
        } catch {
            sendJSON(["jsonrpc": "2.0", "id": NSNull(), "error": rpcError(-32700, error.localizedDescription)], on: connection)
            return
        }
        let id = request["id"] ?? NSNull()
        guard request["jsonrpc"] as? String == "2.0", let method = request["method"] as? String else {
            sendJSON(["jsonrpc": "2.0", "id": id, "error": rpcError(-32600, "invalid request")], on: connection)
            return
        }
        let params = request["params"] as? [String: Any] ?? [:]
        DispatchQueue.main.async { [weak self, weak connection] in
            // The connection is gone when whoever asked hung up, for example while an app held up the main queue.
            guard let self, let connection else { return }
            let outcome = Result { try self.answer(method, params, on: connection) }
            self.queue.async { [weak self, weak connection] in
                guard let self, let connection,
                      self.connections[ObjectIdentifier(connection)] != nil else { return }
                switch outcome {
                case .success(let result):
                    self.sendJSON(["jsonrpc": "2.0", "id": id, "result": result], on: connection)
                case .failure(let error):
                    self.sendJSON(["jsonrpc": "2.0", "id": id, "error": self.rpcError(-32000, error.localizedDescription)], on: connection)
                }
            }
        }
    }

    /// On the main queue. What types asks again and again whether the connection is still there.
    private func answer(_ method: String, _ params: [String: Any], on connection: NWConnection) throws -> Any {
        let isThere = { self.queue.sync { self.connections[ObjectIdentifier(connection)] != nil } }
        switch method {
        case "/runner/enterText": return try AgentRoutes.enterText(params, on: router, while: isThere)
        case "/runner/submit": return try AgentRoutes.submit(params, on: router, while: isThere)
        default: return try router.handle(method: method, params: params)
        }
    }

    private func rpcError(_ code: Int, _ message: String) -> [String: Any] {
        ["code": code, "message": message]
    }

    private func sendJSON(_ value: [String: Any], on connection: NWConnection) {
        // Whoever asked would take silence for an app that hangs.
        let failed: [String: Any] = [
            "jsonrpc": "2.0", "id": value["id"] ?? NSNull(), "error": rpcError(-32603, "the answer is no valid JSON"),
        ]
        let written = [value, failed].compactMap { try? JSONSerialization.data(withJSONObject: $0) }
        guard let data = written.first else { return }
        send(data, opcode: .text, on: connection)
    }

    private func sendText(_ text: String, on connection: NWConnection) {
        send(Data(text.utf8), opcode: .text, on: connection)
    }

    private func broadcast(frame: Data) {
        queue.async { [weak self] in
            guard let self else { return }
            for identifier in self.streamingConnections {
                if let connection = self.connections[identifier] {
                    self.sendFrame(frame, identifier: identifier, on: connection)
                }
            }
        }
    }

    private func sendFrame(_ frame: Data, identifier: ObjectIdentifier, on connection: NWConnection) {
        guard frameSendsInFlight.insert(identifier).inserted else { return }
        let metadata = NWProtocolWebSocket.Metadata(opcode: .binary)
        let context = NWConnection.ContentContext(identifier: "agent-mobile-video", metadata: [metadata])
        connection.send(content: frame, contentContext: context, isComplete: true, completion: .contentProcessed { [weak self, weak connection] error in
            self?.queue.async {
                guard let self else { return }
                self.frameSendsInFlight.remove(identifier)
                if error != nil {
                    self.removeConnection(identifier)
                    connection?.cancel()
                }
            }
        })
    }

    private func send(_ data: Data, opcode: NWProtocolWebSocket.Opcode, on connection: NWConnection) {
        let metadata = NWProtocolWebSocket.Metadata(opcode: opcode)
        let context = NWConnection.ContentContext(identifier: "agent-mobile", metadata: [metadata])
        let identifier = ObjectIdentifier(connection)
        connection.send(content: data, contentContext: context, isComplete: true, completion: .contentProcessed { [weak self, weak connection] error in
            guard error != nil else { return }
            self?.queue.async {
                self?.removeConnection(identifier)
                connection?.cancel()
            }
        })
    }
}
