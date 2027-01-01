import FileProvider

/// Tells the system what is in a folder, and what is new anywhere.
final class Enumerator: NSObject, NSFileProviderEnumerator {
    private let container: NSFileProviderItemIdentifier
    private let provider: FileProvider
    private static let batch = 200

    init(_ container: NSFileProviderItemIdentifier, _ provider: FileProvider) {
        (self.container, self.provider) = (container, provider)
    }

    func invalidate() {}

    func enumerateItems(for observer: NSFileProviderEnumerationObserver, startingAt page: NSFileProviderPage) {
        // The system finds out about single folders when somebody opens them, and hears about everything else as news.
        guard let folder = container.id else { return observer.finishEnumerating(upTo: nil) }
        provider.run({ observer.finishEnumeratingWithError($0) }) { location in
            let items = try location.list(folder: folder).map(FileItem.init)
            for start in stride(from: 0, to: items.count, by: Self.batch) {
                observer.didEnumerate(Array(items[start..<min(start + Self.batch, items.count)]))
            }
            log.info("listed \(items.count) entries, \(Memory.peak) bytes of memory at most")
            observer.finishEnumerating(upTo: nil)
        }
    }

    func enumerateChanges(for observer: NSFileProviderChangeObserver, from anchor: NSFileProviderSyncAnchor) {
        provider.run({ observer.finishEnumeratingWithError($0) }) { [container] location in
            // Somebody is looking at this folder right now, so the server is asked again.
            if let folder = container.id { _ = try location.list(folder: folder) }
            guard let since = String(data: anchor.rawValue, encoding: .utf8).flatMap(UInt64.init),
                let news = try location.news(since: since)
            else { throw NSFileProviderError(.syncAnchorExpired) }
            let changed = news.changed.filter { container.id == nil || $0.parent == container.id }.map(FileItem.init)
            if !changed.isEmpty { observer.didUpdate(changed) }
            if !news.gone.isEmpty { observer.didDeleteItems(withIdentifiers: news.gone.map { .init($0) }) }
            log.info("told \(changed.count) changes and \(news.gone.count) deletions")
            observer.finishEnumeratingChanges(upTo: Self.anchor(news.until), moreComing: news.more)
        }
    }

    func currentSyncAnchor(completionHandler: @escaping (NSFileProviderSyncAnchor?) -> Void) {
        provider.run({ _ in completionHandler(nil) }) { completionHandler(Self.anchor(try $0.latest())) }
    }

    private static func anchor(_ number: UInt64) -> NSFileProviderSyncAnchor {
        NSFileProviderSyncAnchor(Data("\(number)".utf8))
    }
}
