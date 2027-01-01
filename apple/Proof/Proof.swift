import FileProvider
import SwiftUI

/// Shows the folder of a server in Finder or in the Files app, and takes it away again.
struct Proof {
    let domain: NSFileProviderDomain

    init(_ name: String = "Proof") {
        domain = NSFileProviderDomain(
            identifier: NSFileProviderDomainIdentifier(name.lowercased()), displayName: name)
    }

    func show(_ address: String) async throws {
        Shared.set(address: address, of: domain.identifier.rawValue)
        try await NSFileProviderManager.add(domain)
    }

    func remove() async throws {
        try await NSFileProviderManager.remove(domain)
        Shared.set(address: nil, of: domain.identifier.rawValue)
    }
}

#if os(macOS)
/// On the Mac, tests start this program by hand. The name is only needed for a second folder.
@main
enum Main {
    static func main() async {
        let words = Array(CommandLine.arguments.dropFirst())
        do {
            let proof: Proof
            switch (words.first, words.count) {
            case ("show", 2...3):
                proof = Proof(words.count == 3 ? words[2] : "Proof")
                try await proof.show(words[1])
            case ("remove", 1...2):
                try await Proof(words.count == 2 ? words[1] : "Proof").remove()
                return
            case ("where", 1...2): proof = Proof(words.count == 2 ? words[1] : "Proof")
            default:
                print("show <address> [name] | where [name] | remove [name]")
                exit(2)
            }
            if let manager = NSFileProviderManager(for: proof.domain) {
                print(try await manager.getUserVisibleURL(for: .rootContainer).path)
            }
        } catch {
            print("failed: \(error as NSError)")
            exit(1)
        }
    }
}
#else
/// On the iPhone, the variable `MOUNTLI_ADDRESS` says which server to show. If it is empty, the folder goes away.
@main
struct ProofApp: App {
    @State private var state = "…"

    var body: some Scene {
        WindowGroup {
            Text(state).padding().task {
                do {
                    let address = ProcessInfo.processInfo.environment["MOUNTLI_ADDRESS"] ?? "http://127.0.0.1:8718"
                    if address.isEmpty {
                        try await Proof().remove()
                        state = "The folder is gone."
                    } else {
                        try await Proof().show(address)
                        state = "The folder is in the Files app."
                    }
                } catch {
                    state = "\(error as NSError)"
                }
            }
        }
    }
}
#endif
