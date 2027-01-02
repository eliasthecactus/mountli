#if os(iOS)
import FileProvider

/// The files of all locations. The system may create several providers for the same one, but only one can work with the
/// files. They are in the folder of the extension: iOS ends a process that sleeps with an open database in a folder that
/// it shares with others.
enum Places {
    private static let lock = NSLock()
    private static var open: [String: Location] = [:]
    private static let folder = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("locations", isDirectory: true)

    static func location(_ name: String) throws -> Location {
        lock.lock()
        defer { lock.unlock() }
        if let known = open[name] { return known }
        let place: Shared.Place?
        do {
            place = try Shared.place(of: name)
        } catch {
            // The phone was not unlocked yet since it was started.
            log.error("the keychain does not open: \((error as NSError).code)")
            throw NSFileProviderError(.serverUnreachable)
        }
        guard let place else { throw NSFileProviderError(.notAuthenticated) }
        let location = try Location.here(
            folder: folder.appendingPathComponent(name).path, target: place.target, secrets: place.secrets,
            readOnly: place.readOnly, never: place.never ?? [], saveMoney: place.saveMoney ?? false)
        open[name] = location
        return location
    }

    /// The next question opens the files again, with the new settings.
    static func renew(_ name: String) {
        lock.lock()
        defer { lock.unlock() }
        open.removeValue(forKey: name)?.end()
    }

    static func forget(_ name: String) {
        lock.lock()
        defer { lock.unlock() }
        open.removeValue(forKey: name)?.end()
        try? FileManager.default.removeItem(at: folder.appendingPathComponent(name))
        Shared.gone.removeAll { $0 == name }
    }

    /// Locations that were removed while the app could not reach the extension.
    static func clean() {
        Shared.gone.forEach(forget)
    }
}

/// The app is connected over this, see `apple/App/Phone.swift`.
extension FileProvider: NSFileProviderServicing {
    func supportedServiceSources(
        for itemIdentifier: NSFileProviderItemIdentifier,
        completionHandler: @escaping ([NSFileProviderServiceSource]?, Error?) -> Void
    ) -> Progress {
        completionHandler(itemIdentifier == .rootContainer ? [Service(self)] : [], nil)
        return Progress()
    }
}

private final class Service: NSObject, NSFileProviderServiceSource, NSXPCListenerDelegate, Window {
    private let provider: FileProvider
    private var listener: NSXPCListener?

    init(_ provider: FileProvider) { self.provider = provider }

    let serviceName = Shared.window
    /// Other apps that may see the files cannot use it.
    let isRestricted = true

    func makeListenerEndpoint() throws -> NSXPCListenerEndpoint {
        let listener = NSXPCListener.anonymous()
        listener.delegate = self
        listener.resume()
        self.listener = listener
        return listener.endpoint
    }

    func listener(_ listener: NSXPCListener, shouldAcceptNewConnection connection: NSXPCConnection) -> Bool {
        connection.exportedInterface = NSXPCInterface(with: Window.self)
        connection.exportedObject = self
        connection.resume()
        return true
    }

    /// What a person wants to remove from this phone.
    private struct Freed: Decodable {
        struct What: Decodable { let id: UInt64 }
        let Free: What
    }

    func ask(_ wish: Data, reply: @escaping (Data) -> Void) {
        let failed = { (_: Error) in reply(Data(#"{"Err":{"Here":"the files cannot be opened"}}"#.utf8)) }
        provider.run(failed) { [provider] location in
            let looks = wish == Data(#""Look""#.utf8)
            reply(location.window(wish: wish))
            if looks { return }
            if let freed = try? JSONDecoder().decode(Freed.self, from: wish) {
                provider.manager?.evictItem(identifier: .init(freed.Free.id)) { error in
                    if let error { log.error("iOS keeps a copy: \((error as NSError).code)") }
                }
            }
            provider.manager?.signalEnumerator(for: .workingSet) { _ in }
        }
    }

    func renew(reply: @escaping () -> Void) {
        Places.renew(provider.name)
        reply()
    }

    func forget(reply: @escaping () -> Void) {
        Places.forget(provider.name)
        reply()
    }
}
#endif
