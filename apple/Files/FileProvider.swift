import FileProvider
import UniformTypeIdentifiers
import os

let log = Logger(subsystem: "ch.benavo.mountli", category: "files")

/// The system starts this when somebody looks at a location in Finder or in the Files app, and ends it when it likes.
/// It translates between the system and Mountli and decides nothing itself.
final class FileProvider: NSObject, NSFileProviderReplicatedExtension {
    let manager: NSFileProviderManager?
    let name: String
    /// Files that are on their way between the system and Mountli.
    private let exchange: URL?
    /// Mountli's functions wait for an answer, so they run on threads of their own.
    private let queue = DispatchQueue(label: "ch.benavo.mountli.files", attributes: .concurrent)
    #if os(macOS)
    private let ahead = Ahead()
    private let app: Location?

    required init(domain: NSFileProviderDomain) {
        manager = NSFileProviderManager(for: domain)
        name = domain.identifier.rawValue
        // The first part says which copy of Mountli it belongs to.
        let place = name.split(separator: "-", maxSplits: 1).first.map(String.init) ?? name
        exchange = Shared.folder?.appendingPathComponent("exchange/\(place)", isDirectory: true)
        app = Shared.folder.map { [name] in
            Location.inApp(socket: $0.appendingPathComponent(place).path, location: name)
        }
        super.init()
        if app == nil { log.error("the extension does not know where the files are") }
    }

    private func location() throws -> Location {
        guard let app else { throw NSFileProviderError(.notAuthenticated) }
        return app
    }
    #else
    required init(domain: NSFileProviderDomain) {
        manager = NSFileProviderManager(for: domain)
        name = domain.identifier.rawValue
        exchange = FileManager.default.temporaryDirectory.appendingPathComponent(name, isDirectory: true)
        super.init()
        queue.async { Places.clean() }
    }

    private func location() throws -> Location { try Places.location(name) }
    #endif

    func invalidate() {}

    /// Runs `work` on a thread that may wait, and turns every problem into one that the system understands.
    func run(_ failed: @escaping (Error) -> Void, _ work: @escaping (Location) throws -> Void) {
        queue.async { [self] in
            do {
                try work(location())
            } catch {
                log.error("a question of the system failed: \(Self.kind(of: error), privacy: .public)")
                failed(Self.translate(error))
            }
        }
    }

    func item(
        for identifier: NSFileProviderItemIdentifier, request: NSFileProviderRequest,
        completionHandler: @escaping (NSFileProviderItem?, Error?) -> Void
    ) -> Progress {
        run({ completionHandler(nil, $0) }) { location in
            guard let id = identifier.id else { throw NSFileProviderError(.noSuchItem) }
            completionHandler(FileItem(try location.about(id: id)), nil)
        }
        return Progress()
    }

    func enumerator(
        for container: NSFileProviderItemIdentifier, request: NSFileProviderRequest
    ) throws -> NSFileProviderEnumerator {
        Enumerator(container, self)
    }

    // MARK: - From the server

    func fetchContents(
        for identifier: NSFileProviderItemIdentifier, version: NSFileProviderItemVersion?,
        request: NSFileProviderRequest,
        completionHandler: @escaping (URL?, NSFileProviderItem?, Error?) -> Void
    ) -> Progress {
        fetch(identifier, range: { 0..<$0.size }) { result in
            switch result {
            case .success(let (file, item, _)): completionHandler(file, item, nil)
            case .failure(let error): completionHandler(nil, nil, error)
            }
        }
    }

    /// Fetches a part of a file into a file of our own, which the system then takes over.
    private func fetch(
        _ identifier: NSFileProviderItemIdentifier, version: NSFileProviderItemVersion? = nil,
        range: @escaping (Item) -> Range<UInt64>,
        done: @escaping (Result<(URL, FileItem, Range<UInt64>), Error>) -> Void
    ) -> Progress {
        let transfer = Transfer()
        let progress = Progress()
        progress.kind = .file
        progress.fileOperationKind = .downloading
        progress.cancellationHandler = { transfer.cancel() }
        run({ done(.failure($0)) }) { [self] location in
            guard let id = identifier.id else { throw NSFileProviderError(.noSuchItem) }
            var tries = 0
            while true {
                let item = try location.about(id: id)
                #if os(macOS)
                // A part of another version would not fit to what the system already has.
                if let version, version.edition != item.edition {
                    throw NSFileProviderError(.versionNoLongerAvailable)
                }
                #endif
                let range = range(item)
                progress.totalUnitCount = Int64(range.count)
                let target = try place()
                do {
                    let fetched = try location.fetch(
                        id: id, start: range.lowerBound, end: range.upperBound, to: target.path,
                        transfer: transfer, listener: Counter(progress))
                    log.info("fetched \(range.count) bytes, \(Memory.peak) bytes of memory at most")
                    return done(.success((target, FileItem(fetched), range)))
                } catch {
                    try? FileManager.default.removeItem(at: target)
                    // Somebody has just changed it. What Mountli knows now is the new version.
                    guard case Refusal.Because("changed", _) = error, tries < 3 else { throw error }
                    tries += 1
                }
            }
        }
        return progress
    }

    /// A new place for a file that is on its way.
    private func place() throws -> URL {
        guard let exchange else { throw CocoaError(.fileNoSuchFile) }
        try FileManager.default.createDirectory(at: exchange, withIntermediateDirectories: true)
        return exchange.appendingPathComponent(UUID().uuidString)
    }

    // MARK: - To the server

    /// The file belongs to the system and disappears, and the app cannot open it. On this disk, a copy takes no space.
    private func handOver<T>(_ contents: URL, _ work: (String) throws -> T) throws -> T {
        let copy = try place()
        defer { try? FileManager.default.removeItem(at: copy) }
        try FileManager.default.copyItem(at: contents, to: copy)
        return try work(copy.path)
    }

    /// The iPhone ends the extension soon after the last answer, so most changes are sent before it.
    private func settle(_ location: Location, _ item: Item) throws -> FileItem {
        #if os(iOS)
        if location.settle(seconds: 20) { return FileItem(try location.about(id: item.id)) }
        #endif
        return FileItem(item)
    }

    func createItem(
        basedOn template: NSFileProviderItem, fields: NSFileProviderItemFields, contents: URL?,
        options: NSFileProviderCreateItemOptions, request: NSFileProviderRequest,
        completionHandler: @escaping (NSFileProviderItem?, NSFileProviderItemFields, Bool, Error?) -> Void
    ) -> Progress {
        run({ completionHandler(nil, [], false, $0) }) { [self] location in
            guard let folder = template.parentItemIdentifier.id else { throw NSFileProviderError(.noSuchItem) }
            let name = template.filename
            let type = template.contentType ?? .data
            if type.conforms(to: .symbolicLink) || type.conforms(to: .aliasFile) && contents == nil { throw Self.staysHere }
            if type.conforms(to: .directory) {
                let item = try location.createFolder(folder: folder, name: name)
                return completionHandler(FileItem(item), [], false, nil)
            }
            guard let contents else {
                // The system has only the name left, for example after it has lost its own data.
                let item = try location.list(folder: folder).first { $0.name == name && !$0.folder }
                return completionHandler(item.map(FileItem.init), [], false, nil)
            }
            let item = try handOver(contents) {
                try location.create(folder: folder, name: name, from: $0, modified: Self.time(template))
            }
            completionHandler(try settle(location, item), [], false, nil)
        }
        return Progress()
    }

    func modifyItem(
        _ item: NSFileProviderItem, baseVersion: NSFileProviderItemVersion, changedFields: NSFileProviderItemFields,
        contents: URL?, options: NSFileProviderModifyItemOptions, request: NSFileProviderRequest,
        completionHandler: @escaping (NSFileProviderItem?, NSFileProviderItemFields, Bool, Error?) -> Void
    ) -> Progress {
        run({ completionHandler(nil, [], false, $0) }) { [self] location in
            guard let id = item.itemIdentifier.id else { throw NSFileProviderError(.noSuchItem) }
            let name = changedFields.contains(.filename) ? item.filename : nil
            let folder = changedFields.contains(.parentItemIdentifier) ? item.parentItemIdentifier.id : nil
            let change = { (from: String?) in
                try location.change(
                    id: id, edition: baseVersion.edition, folder: folder, name: name, from: from,
                    modified: from == nil ? nil : Self.time(item))
            }
            let changed: Item
            if changedFields.contains(.contents), let contents {
                changed = try handOver(contents, change)
            } else if name != nil || folder != nil {
                changed = try change(nil)
            } else {
                // Colours, dates and other things that a server does not know.
                changed = try location.about(id: id)
            }
            completionHandler(try settle(location, changed), [], false, nil)
        }
        return Progress()
    }

    func deleteItem(
        identifier: NSFileProviderItemIdentifier, baseVersion: NSFileProviderItemVersion,
        options: NSFileProviderDeleteItemOptions, request: NSFileProviderRequest,
        completionHandler: @escaping (Error?) -> Void
    ) -> Progress {
        run({ completionHandler($0) }) { location in
            guard let id = identifier.id else { return completionHandler(nil) }
            do {
                try location.delete(id: id, edition: baseVersion.edition, all: options.contains(.recursive))
                #if os(iOS)
                _ = location.settle(seconds: 20)
                #endif
                completionHandler(nil)
            } catch Refusal.Because("newer", _) {
                // The system gets the new version back.
                throw NSError.fileProviderErrorForRejectedDeletion(of: FileItem(try location.about(id: id)))
            } catch Refusal.Because("refused", _) where !options.contains(.recursive) {
                throw NSFileProviderError(.directoryNotEmpty)
            }
        }
        return Progress()
    }

    private static func time(_ item: NSFileProviderItem) -> UInt64 {
        let date = (item.contentModificationDate ?? nil) ?? Date()
        return UInt64(max(0, date.timeIntervalSince1970 * 1000))
    }

    // MARK: - Problems

    /// The system keeps such a file on this device and does not ask again.
    private static var staysHere: Error {
        if #available(macOS 14.4, iOS 17.4, *) { return NSFileProviderError(.excludedFromSync) }
        return CocoaError(.featureUnsupported)
    }

    static func translate(_ error: Error) -> Error {
        guard case Refusal.Because(let code, let message) = error else { return error }
        return switch code {
        case "absent", "unknown": NSFileProviderError(.noSuchItem)
        case "login", "fingerprint", "address": NSFileProviderError(.notAuthenticated)
        case "vault-password", "vault-empty", "vault-missing", "vault-unusable": NSFileProviderError(.notAuthenticated)
        case "unreachable", "asleep": NSFileProviderError(.serverUnreachable)
        case "cancelled": CocoaError(.userCancelled)
        case "stays": staysHere
        case "full": NSFileProviderError(.insufficientQuota)
        case "refused": CocoaError(.fileWriteNoPermission, userInfo: [NSLocalizedDescriptionKey: message])
        // Another moment may be better.
        default: NSFileProviderError(.cannotSynchronize, userInfo: [NSLocalizedDescriptionKey: message])
        }
    }

    /// For the log, which never contains names or addresses.
    private static func kind(of error: Error) -> String {
        if case Refusal.Because(let code, _) = error { return code }
        return "\((error as NSError).domain) \((error as NSError).code)"
    }
}

#if os(macOS)
extension FileProvider: NSFileProviderPartialContentFetching {
    /// Only the Mac can fetch parts of a file. An iPhone always wants all of it.
    func fetchPartialContents(
        for identifier: NSFileProviderItemIdentifier, version: NSFileProviderItemVersion,
        request: NSFileProviderRequest, minimalRange: NSRange, aligningTo alignment: Int,
        options: NSFileProviderFetchContentsOptions,
        completionHandler: @escaping (
            URL?, NSFileProviderItem?, NSRange, NSFileProviderMaterializationFlags, Error?
        ) -> Void
    ) -> Progress {
        let wanted = UInt64(minimalRange.location)..<UInt64(minimalRange.location + minimalRange.length)
        let start = Date()
        let range = { [ahead] (item: Item) in
            ahead.range(item.id, wanted, size: item.size, unit: UInt64(alignment))
        }
        return fetch(identifier, version: version, range: range) { [ahead] result in
            switch result {
            case .success(let (file, item, range)):
                ahead.arrived(item.item.id, range, after: Date().timeIntervalSince(start))
                let fetched = NSRange(location: Int(range.lowerBound), length: range.count)
                completionHandler(file, item, fetched, [], nil)
            case .failure(let error):
                completionHandler(nil, nil, NSRange(), [], error)
            }
        }
    }
}
#endif

private final class Counter: Listener {
    private let progress: Progress

    init(_ progress: Progress) { self.progress = progress }

    func arrived(bytes: UInt64) { progress.completedUnitCount = Int64(bytes) }
}
