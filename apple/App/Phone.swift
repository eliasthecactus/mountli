import FileProvider

/// The way from the app to the extension. The other half is `crates/system/src/phone.rs`, which finds this class by its
/// name.
@objc(MountliPhone) final class Phone: NSObject {
    private struct Order: Decodable {
        var what: String
        var id: String?
        var name: String?
        var place: Shared.Place?
        var ids: [String]?
        var wish: String?
        var ask: Bool?
    }

    /// `photos` brings the new ones into the locations that want them, and says whether all have arrived. That takes time.
    @objc(begin:) static func begin(_ photos: @escaping () -> Bool) { Later.begin(photos) }

    @objc(ask:reply:) static func ask(_ question: String, reply: @escaping (String) -> Void) {
        Task {
            var answer: [String: String]
            do {
                let order = try JSONDecoder().decode(Order.self, from: Data(question.utf8))
                answer = ["ok": try await carryOut(order)]
            } catch {
                answer = ["error": error.localizedDescription]
            }
            let text = (try? JSONEncoder().encode(answer)).flatMap { String(data: $0, encoding: .utf8) }
            reply(text ?? #"{"error":"this cannot be written down"}"#)
        }
    }

    private static func carryOut(_ order: Order) async throws -> String {
        switch (order.what, order.id) {
        case ("show", let id?):
            guard let place = order.place else { break }
            return try await Desk.show(id, name: order.name ?? "Mountli", place)
        case ("remove", let id?):
            try await Desk.remove(id)
            return ""
        case ("only", _):
            try await Desk.only(order.ids ?? [])
            return ""
        case ("allowed", let id?):
            return String(try await Desk.allowed(id))
        case ("wish", let id?):
            return String(decoding: try await Desk.ask(id, Data((order.wish ?? "").utf8)), as: UTF8.self)
        case ("see photos", _):
            return String(await Camera.sees(ask: order.ask ?? false))
        case ("bring photos", _):
            await Later.again()
            return ""
        case ("photos", _):
            return try text(Camera.all())
        case ("copy", _):
            return try text(await Camera.copy(order.ids ?? []))
        default: break
        }
        throw CocoaError(.featureUnsupported)
    }
}

private func text(_ answer: some Encodable) throws -> String {
    String(decoding: try JSONEncoder().encode(answer), as: UTF8.self)
}

enum Desk {
    private static func domain(_ id: String, _ name: String = "") -> NSFileProviderDomain {
        NSFileProviderDomain(identifier: .init(id), displayName: name)
    }

    /// Answers with the place of the folder in the Files app.
    static func show(_ id: String, name: String, _ place: Shared.Place) async throws -> String {
        let old = try Shared.place(of: id)
        if old != place { try Shared.set(place, of: id) }
        let domain = domain(id, name)
        // Also gives an existing one its new name.
        try await NSFileProviderManager.add(domain)
        guard let manager = NSFileProviderManager(for: domain) else { throw CocoaError(.featureUnsupported) }
        if let old, old != place {
            _ = try? await window(id) { window, done in window.renew { done(.success(Data())) } }
            if old.readOnly != place.readOnly { try? await manager.reimportItems(below: .rootContainer) }
            // What had to stay here before may go to the server now.
            if old.never != place.never { try? await manager.signalErrorResolved(NSFileProviderError(.excludedFromSync)) }
        }
        try? await manager.signalEnumerator(for: .workingSet)
        return (try? await manager.getUserVisibleURL(for: .rootContainer).path) ?? ""
    }

    static func remove(_ id: String) async throws {
        // The extension has the files. If it cannot be reached, it cleans up the next time it starts.
        Shared.gone.append(id)
        _ = try? await window(id) { window, done in window.forget { done(.success(Data())) } }
        try await NSFileProviderManager.remove(domain(id))
        try Shared.set(nil, of: id)
    }

    static func only(_ ids: [String]) async throws {
        for domain in try await NSFileProviderManager.domains() where !ids.contains(domain.identifier.rawValue) {
            try await remove(domain.identifier.rawValue)
        }
    }

    /// Only a person can switch on a new folder, in the Files app.
    static func allowed(_ id: String) async throws -> Bool {
        try await NSFileProviderManager.domains().first { $0.identifier.rawValue == id }?.userEnabled ?? true
    }

    static func ask(_ id: String, _ wish: Data) async throws -> Data {
        try await window(id) { window, done in window.ask(wish) { done(.success($0)) } }
    }

    /// Says whether the server has everything now. This takes as long as something moves.
    static func finish(_ id: String) async -> Bool {
        let answer = try? await ask(id, Data(#""Finish""#.utf8))
        return answer.map { String(decoding: $0, as: UTF8.self) } == #"{"Ok":"Done"}"#
    }

    /// Every question gets a line of its own. A line that stays open does not keep the extension awake: iOS lets it
    /// sleep a few seconds after the last request for its service, and a question to it would wait for ever.
    private static func window(
        _ id: String, _ work: (Window, @escaping (Result<Data, Error>) -> Void) -> Void
    ) async throws -> Data {
        guard let manager = NSFileProviderManager(for: domain(id)),
            let service = try await manager.service(named: Shared.window, for: .rootContainer)
        else { throw NSFileProviderError(.providerNotFound) }
        let line = try await service.fileProviderConnection()
        line.remoteObjectInterface = NSXPCInterface(with: Window.self)
        line.resume()
        // The extension stays awake as long as somebody holds on to its service.
        defer { withExtendedLifetime((manager, service)) { line.invalidate() } }
        return try await withCheckedThrowingContinuation { answer in
            let once = Once(answer)
            let window = line.remoteObjectProxyWithErrorHandler { once.done(.failure($0)) } as? Window
            guard let window else { return once.done(.failure(CocoaError(.xpcConnectionInvalid))) }
            work(window, once.done)
        }
    }
}

/// Something can answer and fail at the same moment.
final class Once: @unchecked Sendable {
    private let lock = NSLock()
    private var answer: CheckedContinuation<Data, Error>?

    init(_ answer: CheckedContinuation<Data, Error>) { self.answer = answer }

    func done(_ result: Result<Data, Error>) {
        lock.lock()
        let waiting = answer
        answer = nil
        lock.unlock()
        waiting?.resume(with: result)
    }
}
