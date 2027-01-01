import FileProvider
import os

let log = Logger(subsystem: "ch.benavo.mountli", category: "files")

/// The system starts this when somebody looks at a location in Finder or in the Files app, and ends it when it likes.
/// It translates between the system and Mountli and decides nothing itself. Read only for now.
final class FileProvider: NSObject, NSFileProviderReplicatedExtension {
    let folders: Folders?
    private let manager: NSFileProviderManager?
    /// Mountli's functions wait for the server, so they run on threads of their own.
    private let queue = DispatchQueue(label: "ch.benavo.mountli.files", attributes: .concurrent)
    #if os(macOS)
    private let ahead = Ahead()
    #endif

    required init(domain: NSFileProviderDomain) {
        manager = NSFileProviderManager(for: domain)
        let address = Shared.address(of: domain.identifier.rawValue)
        folders = address.flatMap { try? Location.webdav(address: $0, user: "", password: "") }.map(Folders.init)
        super.init()
        if folders == nil { log.error("the extension does not know where the files are") }
    }

    func invalidate() {}

    /// Runs `work` on a thread that may wait, and turns every problem into one that the system understands.
    func run(_ failed: @escaping (Error) -> Void, _ work: @escaping (Folders) throws -> Void) {
        queue.async { [folders] in
            do {
                guard let folders else { throw NSFileProviderError(.notAuthenticated) }
                try work(folders)
            } catch {
                log.error("a question of the system failed: \(Self.kind(of: error), privacy: .public)")
                failed(Self.translate(error))
            }
        }
    }

    func item(
        for identifier: NSFileProviderItemIdentifier,
        request: NSFileProviderRequest,
        completionHandler: @escaping (NSFileProviderItem?, Error?) -> Void
    ) -> Progress {
        run({ completionHandler(nil, $0) }) { completionHandler(try $0.item(identifier), nil) }
        return Progress()
    }

    func enumerator(
        for container: NSFileProviderItemIdentifier,
        request: NSFileProviderRequest
    ) throws -> NSFileProviderEnumerator {
        Enumerator(container, self)
    }

    func fetchContents(
        for identifier: NSFileProviderItemIdentifier,
        version: NSFileProviderItemVersion?,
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
        _ identifier: NSFileProviderItemIdentifier,
        range: @escaping (FileItem) -> Range<UInt64>,
        done: @escaping (Result<(URL, FileItem, Range<UInt64>), Error>) -> Void
    ) -> Progress {
        let transfer = Transfer()
        let progress = Progress()
        progress.kind = .file
        progress.fileOperationKind = .downloading
        progress.cancellationHandler = { transfer.cancel() }
        run({ done(.failure($0)) }) { [manager] folders in
            guard let manager else { throw NSFileProviderError(.providerNotFound) }
            let item = try folders.item(identifier)
            let range = range(item)
            progress.totalUnitCount = Int64(range.count)
            let target = try manager.temporaryDirectoryURL().appendingPathComponent(UUID().uuidString)
            do {
                try folders.location.save(
                    file: item.path, start: range.lowerBound, end: range.upperBound, target: target.path,
                    transfer: transfer, listener: Counter(progress))
            } catch {
                try? FileManager.default.removeItem(at: target)
                throw error
            }
            log.info("fetched \(range.count) bytes, \(Memory.peak) bytes of memory at most")
            done(.success((target, item, range)))
        }
        return progress
    }

    // MARK: - Nothing can be changed yet

    func createItem(
        basedOn template: NSFileProviderItem, fields: NSFileProviderItemFields, contents: URL?,
        options: NSFileProviderCreateItemOptions, request: NSFileProviderRequest,
        completionHandler: @escaping (NSFileProviderItem?, NSFileProviderItemFields, Bool, Error?) -> Void
    ) -> Progress {
        completionHandler(nil, [], false, CocoaError(.fileWriteNoPermission))
        return Progress()
    }

    func modifyItem(
        _ item: NSFileProviderItem, baseVersion: NSFileProviderItemVersion, changedFields: NSFileProviderItemFields,
        contents: URL?, options: NSFileProviderModifyItemOptions, request: NSFileProviderRequest,
        completionHandler: @escaping (NSFileProviderItem?, NSFileProviderItemFields, Bool, Error?) -> Void
    ) -> Progress {
        completionHandler(nil, [], false, CocoaError(.fileWriteNoPermission))
        return Progress()
    }

    func deleteItem(
        identifier: NSFileProviderItemIdentifier, baseVersion: NSFileProviderItemVersion,
        options: NSFileProviderDeleteItemOptions, request: NSFileProviderRequest,
        completionHandler: @escaping (Error?) -> Void
    ) -> Progress {
        completionHandler(CocoaError(.fileWriteNoPermission))
        return Progress()
    }

    // MARK: - Problems

    static func translate(_ error: Error) -> Error {
        switch error {
        case Problem.Absent: NSFileProviderError(.noSuchItem)
        case Problem.Login: NSFileProviderError(.notAuthenticated)
        case Problem.Refused: CocoaError(.fileReadNoPermission)
        case Problem.Unreachable: NSFileProviderError(.serverUnreachable)
        case Problem.Cancelled: CocoaError(.userCancelled)
        case Problem.Here: CocoaError(.fileWriteUnknown)
        default: error
        }
    }

    /// For the log, which never contains names or addresses.
    private static func kind(of error: Error) -> String {
        guard let problem = error as? Problem else { return "\((error as NSError).domain) \((error as NSError).code)" }
        return String(describing: problem).components(separatedBy: "(")[0]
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
        let range = { [ahead] (item: FileItem) in
            ahead.range(item.path, wanted, size: item.size, unit: UInt64(alignment))
        }
        return fetch(identifier, range: range) { [ahead] result in
            switch result {
            case .success(let (file, item, range)):
                ahead.arrived(item.path, range, after: Date().timeIntervalSince(start))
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

    func arrived(bytes: UInt64) { progress.completedUnitCount += Int64(bytes) }
}
