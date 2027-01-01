import FileProvider
import UniformTypeIdentifiers

extension NSFileProviderItemIdentifier {
    /// Mountli gives every file a number, which stays when the file gets another name or another folder.
    init(_ id: UInt64) { self = id == FileItem.root ? .rootContainer : Self("\(id)") }

    /// Nothing for the trash, and for what was not created yet.
    var id: UInt64? { self == .rootContainer ? FileItem.root : UInt64(rawValue) }
}

extension NSFileProviderItemVersion {
    /// Which content the system knows. Without one, it is the oldest.
    var edition: UInt64 { String(data: contentVersion, encoding: .utf8).flatMap(UInt64.init) ?? 0 }
}

/// A file or folder as the system sees it.
final class FileItem: NSObject, NSFileProviderItem {
    static let root: UInt64 = 1
    let item: Item

    init(_ item: Item) { self.item = item }

    var itemIdentifier: NSFileProviderItemIdentifier { .init(item.id) }
    var parentItemIdentifier: NSFileProviderItemIdentifier { .init(item.parent) }
    var filename: String { item.id == Self.root ? "Mountli" : item.name }

    var contentType: UTType {
        let ending = (item.name as NSString).pathExtension
        if item.folder { return UTType(filenameExtension: ending, conformingTo: .package) ?? .folder }
        return UTType(filenameExtension: ending) ?? .data
    }

    var capabilities: NSFileProviderItemCapabilities {
        var all: NSFileProviderItemCapabilities = item.folder ? [.allowsContentEnumerating] : [.allowsReading]
        #if targetEnvironment(simulator)
        // The simulator cannot create entries that are only readable ("operation not permitted") and shows an empty
        // folder. Mountli itself still refuses changes.
        all.insert(.allowsWriting)
        #endif
        if item.writable {
            all.insert(item.folder ? .allowsAddingSubItems : .allowsWriting)
            if item.id != Self.root { all.formUnion([.allowsRenaming, .allowsReparenting, .allowsDeleting]) }
        }
        return all
    }

    #if os(macOS)
    /// Fetch a file when it is opened, unless a person wants it here. Without this, macOS keeps every copy of a file
    /// that can only be read.
    /// What is in a folder does the same as the folder, so a kept folder is enough.
    var contentPolicy: NSFileProviderContentPolicy {
        if item.kept { return .downloadEagerlyAndKeepDownloaded }
        return item.id == Self.root ? .downloadLazily : .inherited
    }
    #endif

    var documentSize: NSNumber? { item.folder ? nil : NSNumber(value: item.size) }
    var contentModificationDate: Date? { Date(timeIntervalSince1970: Double(item.modified) / 1000) }
    var creationDate: Date? { contentModificationDate }
    var isUploaded: Bool { item.uploaded }
    var isUploading: Bool { !item.uploaded }

    var itemVersion: NSFileProviderItemVersion {
        NSFileProviderItemVersion(
            contentVersion: Data("\(item.edition)".utf8), metadataVersion: Data("\(item.about)".utf8))
    }
}
