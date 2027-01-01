import Foundation

/// What the app and the extension share. They are separate programs with one folder in common, the app group.
enum Shared {
    static let folder: URL? = (Bundle.main.object(forInfoDictionaryKey: "MountliGroup") as? String)
        .flatMap { FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: $0) }

    #if os(iOS)
    /// An iPhone has no app in the background, so the extension reads itself where the files are.
    struct Place: Codable {
        /// What the app knows about the server, as Mountli writes it down.
        var target: String
        var secrets: String
        var readOnly = false
    }

    private static func file(of domain: String) -> URL? {
        folder?.appendingPathComponent("places", isDirectory: true).appendingPathComponent(domain)
    }

    static func place(of domain: String) -> Place? {
        file(of: domain).flatMap { try? Data(contentsOf: $0) }.flatMap { try? JSONDecoder().decode(Place.self, from: $0) }
    }

    static func set(_ place: Place?, of domain: String) throws {
        guard let file = file(of: domain) else { throw CocoaError(.fileNoSuchFile) }
        guard let place else { return try FileManager.default.removeItem(at: file) }
        try FileManager.default.createDirectory(
            at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        // Readable only after the phone was unlocked once.
        try JSONEncoder().encode(place).write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }
    #endif
}
