import FileProvider
import UniformTypeIdentifiers

/// A file or folder as the system sees it. For now its path is its identity, which is enough as long as nothing can be
/// renamed.
final class FileItem: NSObject, NSFileProviderItem {
    let path: String
    let size: UInt64
    private let folder: Bool
    private let modified: Date?

    init(path: String, folder: Bool, size: UInt64, modified: Date?) {
        (self.path, self.folder, self.size, self.modified) = (path, folder, size, modified)
    }

    var itemIdentifier: NSFileProviderItemIdentifier {
        path == "/" ? .rootContainer : NSFileProviderItemIdentifier(path)
    }

    var parentItemIdentifier: NSFileProviderItemIdentifier {
        let parent = (path as NSString).deletingLastPathComponent
        return parent == "/" ? .rootContainer : NSFileProviderItemIdentifier(parent)
    }

    var filename: String { path == "/" ? "Mountli" : (path as NSString).lastPathComponent }

    var contentType: UTType {
        folder ? .folder : UTType(filenameExtension: (path as NSString).pathExtension) ?? .data
    }

    var capabilities: NSFileProviderItemCapabilities {
        #if targetEnvironment(simulator)
        // The simulator cannot create entries that are only readable ("operation not permitted") and shows an empty
        // folder. Changes are still refused by the extension itself.
        return folder ? [.allowsContentEnumerating, .allowsWriting] : [.allowsReading, .allowsWriting]
        #else
        return folder ? [.allowsContentEnumerating] : [.allowsReading]
        #endif
    }

    #if os(macOS)
    /// Fetch a file when it is opened, and let the system or a person remove the local copy again. Without this line,
    /// macOS keeps every copy of a file that can only be read.
    var contentPolicy: NSFileProviderContentPolicy { .downloadLazily }
    #endif

    var documentSize: NSNumber? { folder ? nil : NSNumber(value: size) }
    var contentModificationDate: Date? { modified }
    var creationDate: Date? { modified }

    var itemVersion: NSFileProviderItemVersion {
        let version = Data("\(size) \(modified?.timeIntervalSince1970 ?? 0)".utf8)
        return NSFileProviderItemVersion(contentVersion: version, metadataVersion: version)
    }
}

/// The system asks for single files again and again, but a server answers with whole folders. The last few folders are
/// kept for a moment. Not more, because memory is tight.
final class Folders {
    let location: Location
    private let lock = NSLock()
    private var recent: [(path: String, time: Date, items: [FileItem])] = []

    init(_ location: Location) { self.location = location }

    func items(in folder: String) throws -> [FileItem] {
        lock.lock()
        let known = recent.first { $0.path == folder && $0.time.timeIntervalSinceNow > -10 }
        lock.unlock()
        if let known { return known.items }
        let start = folder == "/" ? "/" : folder + "/"
        let items = try location.list(folder: folder).map {
            FileItem(path: start + $0.name, folder: $0.folder, size: $0.size, modified: $0.modified)
        }
        lock.lock()
        recent.removeAll { $0.path == folder }
        recent = [(folder, Date(), items)] + recent.prefix(2)
        lock.unlock()
        return items
    }

    func item(_ identifier: NSFileProviderItemIdentifier) throws -> FileItem {
        let path = Self.path(identifier)
        if path == "/" { return FileItem(path: "/", folder: true, size: 0, modified: nil) }
        let parent = (path as NSString).deletingLastPathComponent
        guard let item = try items(in: parent).first(where: { $0.path == path }) else {
            throw NSFileProviderError(.noSuchItem)
        }
        return item
    }

    static func path(_ identifier: NSFileProviderItemIdentifier) -> String {
        identifier == .rootContainer ? "/" : identifier.rawValue
    }
}

/// Tells the system what is in a folder.
final class Enumerator: NSObject, NSFileProviderEnumerator {
    private let container: NSFileProviderItemIdentifier
    private let provider: FileProvider
    private static let batch = 200

    init(_ container: NSFileProviderItemIdentifier, _ provider: FileProvider) {
        (self.container, self.provider) = (container, provider)
    }

    func invalidate() {}

    func enumerateItems(for observer: NSFileProviderEnumerationObserver, startingAt page: NSFileProviderPage) {
        // The trash and the set of everything that changed. There is neither yet.
        if container == .workingSet || container == .trashContainer {
            return observer.finishEnumerating(upTo: nil)
        }
        provider.run({ observer.finishEnumeratingWithError($0) }) { [container] folders in
            let items = try folders.items(in: Folders.path(container))
            for start in stride(from: 0, to: items.count, by: Self.batch) {
                observer.didEnumerate(Array(items[start..<min(start + Self.batch, items.count)]))
            }
            log.info("listed \(items.count) entries, \(Memory.peak) bytes of memory at most")
            observer.finishEnumerating(upTo: nil)
        }
    }

    func enumerateChanges(for observer: NSFileProviderChangeObserver, from anchor: NSFileProviderSyncAnchor) {
        observer.finishEnumeratingChanges(upTo: anchor, moreComing: false)
    }

    func currentSyncAnchor(completionHandler: @escaping (NSFileProviderSyncAnchor?) -> Void) {
        completionHandler(NSFileProviderSyncAnchor(Data("1".utf8)))
    }
}
