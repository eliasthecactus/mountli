import FileProvider
import SwiftUI

/// Shows the folder of a server in the Files app, and takes it away again. The variable `MOUNTLI_TARGET` says which
/// server, as Mountli writes it down. If it is empty, the folder goes away.
@main
struct ProofApp: App {
    @State private var state = "…"
    /// A check begins with a folder of its own, about which the system knows nothing yet.
    private let domain = ProcessInfo.processInfo.environment["MOUNTLI_CHECK"] == nil
        ? NSFileProviderDomain(identifier: .init("proof"), displayName: "Proof")
        : NSFileProviderDomain(identifier: .init("check-\(UUID().uuidString.prefix(8))"), displayName: "Check")

    var body: some Scene {
        WindowGroup {
            Text(state).padding().task {
                do {
                    let set = ProcessInfo.processInfo.environment
                    if set["MOUNTLI_CHECK"] != nil { report("the app runs") }
                    let address = set["MOUNTLI_CHECK"] ?? "http://127.0.0.1:8718"
                    let usual = #"{"provider":"webdav","options":{"address":"\#(address)"}}"#
                    let target = set["MOUNTLI_TARGET"] ?? usual
                    if target.isEmpty {
                        try await NSFileProviderManager.remove(domain)
                        try Shared.set(nil, of: domain.identifier.rawValue)
                        state = "The folder is gone."
                    } else {
                        let place = Shared.Place(target: target, secrets: set["MOUNTLI_SECRETS"] ?? "{}")
                        try Shared.set(place, of: domain.identifier.rawValue)
                        #if targetEnvironment(simulator)
                            domain.testingModes = .alwaysEnabled
                        #endif
                        try await NSFileProviderManager.add(domain)
                        state = "The folder is in the Files app."
                        if let server = set["MOUNTLI_CHECK"].flatMap(URL.init) { await check(server) }
                    }
                } catch {
                    state = "\(error as NSError)"
                }
            }
        }
    }

    /// Used by `scripts/apple.sh check`. The last line says whether everything worked.
    private func check(_ server: URL) async {
        do {
            guard let manager = NSFileProviderManager(for: domain) else { throw CocoaError(.featureUnsupported) }
            report("the folder is added")
            let root = try await manager.getUserVisibleURL(for: .rootContainer)
            report("the folder has a place")
            guard root.startAccessingSecurityScopedResource() else { throw CocoaError(.fileReadNoPermission) }
            defer { root.stopAccessingSecurityScopedResource() }
            let id = domain.identifier.rawValue
            try await Task.detached { try await Check(root: root, server: server, id: id).run() }.value
            state = "Everything works."
            report("works")
        } catch {
            state = "\(error)"
            report("failed: \(error)")
        }
        // What an app says right before its end can get lost on the way to the script, and iOS may end the app as soon as
        // the folder goes away.
        try? await Task.sleep(nanoseconds: 3_000_000_000)
        try? await NSFileProviderManager.remove(domain)
        try? Shared.set(nil, of: domain.identifier.rawValue)
        exit(0)
    }
}
