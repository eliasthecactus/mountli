import FileProvider
import Foundation

/// Uses the folder as any other app does, and asks the server each time whether it has arrived there.
struct Check {
    let root: URL
    /// The address of the test server.
    let server: URL
    /// What the system calls the folder.
    let id: String

    struct Failed: Error, CustomStringConvertible {
        let description: String
    }

    func run() async throws {
        let work = "Check \(UUID().uuidString.prefix(8))"
        let folder = root.appendingPathComponent(work, isDirectory: true)
        try await step("the folder answers") { _ = try await names(in: root) }
        try await step("a new folder") {
            try write(folder) { try FileManager.default.createDirectory(at: $0, withIntermediateDirectories: false) }
            try await arrives { await status("\(work)/") != 404 }
        }
        let letter = folder.appendingPathComponent("Letter & more #1.txt")
        try await step("a new file") {
            try write(letter) { try Data("one".utf8).write(to: $0) }
            try await arrives { await content("\(work)/Letter & more #1.txt") == Data("one".utf8) }
        }
        try await step("a change") {
            try write(letter) { try Data("the second one".utf8).write(to: $0) }
            try await arrives { await content("\(work)/Letter & more #1.txt") == Data("the second one".utf8) }
        }
        try await step("a change that replaces the file") {
            try write(letter) { try Data("the third".utf8).write(to: $0, options: .atomic) }
            try await arrives { await content("\(work)/Letter & more #1.txt") == Data("the third".utf8) }
        }
        let inner = folder.appendingPathComponent("Archive", isDirectory: true)
        let moved = inner.appendingPathComponent("Old letter.txt")
        try await step("a move into a new folder") {
            try write(inner) { try FileManager.default.createDirectory(at: $0, withIntermediateDirectories: false) }
            try move(letter, to: moved)
            try await arrives {
                let (new, old) = (await content("\(work)/Archive/Old letter.txt"), await status("\(work)/Letter & more #1.txt"))
                return new == Data("the third".utf8) && old == 404
            }
        }
        try await step("8 MB") {
            let film = folder.appendingPathComponent("Film.mov")
            let bytes = Data((0..<(8 << 20)).map { UInt8(truncatingIfNeeded: $0 &* 31 &+ $0 >> 8) })
            try write(film) { try bytes.write(to: $0) }
            try await arrives { await content("\(work)/Film.mov") == bytes }
        }
        try await step("photos of this iPhone") { try await photos("\(work)/Camera") }
        try await step("a deletion") {
            try write(moved, .forDeleting) { try FileManager.default.removeItem(at: $0) }
            try await arrives { await status("\(work)/Archive/Old letter.txt") == 404 }
        }
        try await step("a folder with everything in it") {
            try write(folder, .forDeleting) { try FileManager.default.removeItem(at: $0) }
            try await arrives { await status("\(work)/") == 404 }
        }
        try await step("reading a file of the server") {
            let all = try FileManager.default.contentsOfDirectory(at: root, includingPropertiesForKeys: nil)
            guard let odd = all.first(where: { $0.lastPathComponent.hasPrefix("Gr") }) else {
                throw Failed(description: "the file is not in the folder")
            }
            let here = try read(odd)
            let there = await content(odd.lastPathComponent.precomposedStringWithCanonicalMapping)
            guard here == there, !here.isEmpty else { throw Failed(description: "the content is different") }
        }
        try await step("an encrypted folder") { try await encrypted("Encrypted-\(UUID().uuidString.prefix(8))") }
    }

    /// The first question starts the extension. On a slow computer, the system loses its patience with it. Hidden names
    /// belong to the system, such as its own trash.
    private func names(in folder: URL) async throws -> [String] {
        for attempt in 1... {
            do {
                return try FileManager.default.contentsOfDirectory(atPath: folder.path).filter { !$0.hasPrefix(".") }
            } catch where attempt < 20 {
                try await Task.sleep(nanoseconds: 3_000_000_000)
            }
        }
        return []
    }

    /// In the format of rclone, because that needs nothing in the folder. The extension gets the finished key and no
    /// password, as from the app. One location writes, and a second one has to fetch what it reads.
    private func encrypted(_ name: String) async throws {
        let text = Data("nobody else can read this".utf8)
        guard await ask("\(name)/", "MKCOL").0 == 201 else { throw Failed(description: "the server takes no folder") }
        let key = Data((0..<80).map { _ in UInt8.random(in: 0...255) }).base64EncodedString()
        let address = server.appendingPathComponent(name).absoluteString
        let target = #"{"provider":"webdav","options":{"address":"\#(address)","vault":"rclone"}}"#
        let place = Shared.Place(target: target, secrets: #"{"vaultKey":"\#(key)"}"#)
        try await folder(place) { folder in
            let found = try await names(in: folder)
            guard found.isEmpty else { throw Failed(description: "a new folder is not empty: \(found)") }
            try write(folder.appendingPathComponent("Secret.txt")) { try text.write(to: $0) }
            try await arrives {
                let list = String(decoding: await ask("\(name)/", "PROPFIND").1, as: UTF8.self)
                let paths = list.components(separatedBy: "href>").filter { $0.hasPrefix("/\(name)/") }
                guard let path = paths.map({ $0.prefix { $0 != "<" } }).first(where: { !$0.hasSuffix("/") }) else {
                    return false
                }
                let there = await content(String(path)) ?? Data()
                return there.starts(with: Data("RCLONE\0\0".utf8)) && there.count == 32 + 16 + text.count
                    && !list.contains("Secret")
            }
        }
        try await folder(place) { folder in
            let found = try await names(in: folder)
            guard found == ["Secret.txt"] else { throw Failed(description: "the name is different: \(found)") }
            guard try read(folder.appendingPathComponent("Secret.txt")) == text else {
                throw Failed(description: "the content is different")
            }
        }
    }

    /// A location that is only there for a moment.
    private func folder(_ place: Shared.Place, _ work: (URL) async throws -> Void) async throws {
        let id = "secret-\(UUID().uuidString.prefix(8))"
        let domain = NSFileProviderDomain(identifier: .init(id), displayName: "Encrypted")
        #if targetEnvironment(simulator)
            domain.testingModes = .alwaysEnabled
        #endif
        try Shared.set(place, of: id)
        var answer: Result<Void, Error> = .success(())
        do {
            try await NSFileProviderManager.add(domain)
            guard let manager = NSFileProviderManager(for: domain) else { throw CocoaError(.featureUnsupported) }
            let folder = try await manager.getUserVisibleURL(for: .rootContainer)
            guard folder.startAccessingSecurityScopedResource() else { throw CocoaError(.fileReadNoPermission) }
            defer { folder.stopAccessingSecurityScopedResource() }
            try await work(folder)
        } catch {
            answer = .failure(error)
        }
        try? await NSFileProviderManager.remove(domain)
        try? Shared.set(nil, of: id)
        try answer.get()
    }

    /// The way that `crates/system/src/photos.rs` goes as well: the app copies them, and the extension takes the copies.
    private func photos(_ folder: String) async throws {
        struct Wish: Encodable {
            struct Photos: Encodable {
                var folder: String
                var photos: [Camera.File]
            }

            var Photos: Photos
        }
        guard await Camera.sees(ask: false) else { throw Failed(description: "nobody may see the photos") }
        let all = Camera.all()
        let copied = try await Camera.copy(Array(all.prefix(3)))
        let files = copied.flatMap { $0 }
        guard !copied.isEmpty, copied.allSatisfy({ !$0.isEmpty }) else {
            throw Failed(description: "\(files.count) files of \(copied.count) photos, and there are \(all.count)")
        }
        let contents = files.map { try? Data(contentsOf: URL(fileURLWithPath: $0.copy)) }
        let wish = try JSONEncoder().encode(Wish(Photos: .init(folder: folder, photos: files)))
        let answer = String(decoding: try await Desk.ask(id, wish), as: UTF8.self)
        guard answer == #"{"Ok":{"Photos":[\#(files.map { _ in "true" }.joined(separator: ","))]}}"# else {
            throw Failed(description: answer)
        }
        for (file, here) in zip(files, contents) {
            let there = await content("\(folder)/\(file.month)/\(file.name)")
            guard let here, here == there, UInt64(here.count) == file.size else {
                throw Failed(description: "\(file.name) is different on the server")
            }
            guard !FileManager.default.fileExists(atPath: file.copy) else {
                throw Failed(description: "the copy of \(file.name) is still here")
            }
        }
        report("\(files.count) files of \(copied.count) photos")
    }

    private func step(_ name: String, _ work: () async throws -> Void) async throws {
        let start = Date()
        report("\(name) …")
        do { try await work() } catch { throw Failed(description: "\(name): \(error)") }
        report("\(name): \(Int(Date().timeIntervalSince(start) * 1000)) ms")
    }

    private func arrives(_ there: () async -> Bool) async throws {
        // The system decides when it tells us about a change. On a busy computer, that takes its time.
        for _ in 0..<2400 {
            if await there() { return }
            try await Task.sleep(nanoseconds: 100_000_000)
        }
        throw Failed(description: "the server does not have it after four minutes")
    }

    // MARK: - The folder

    private func write(
        _ url: URL, _ options: NSFileCoordinator.WritingOptions = [], _ work: (URL) throws -> Void
    ) throws {
        var problem: NSError?
        var result: Result<Void, Error>?
        NSFileCoordinator().coordinate(writingItemAt: url, options: options, error: &problem) { url in
            result = Result { try work(url) }
        }
        if let problem { throw problem }
        try result?.get()
    }

    private func move(_ from: URL, to: URL) throws {
        var problem: NSError?
        var result: Result<Void, Error>?
        let coordinator = NSFileCoordinator()
        coordinator.coordinate(
            writingItemAt: from, options: .forMoving, writingItemAt: to, options: .forReplacing, error: &problem
        ) { from, to in
            result = Result { try FileManager.default.moveItem(at: from, to: to) }
            coordinator.item(at: from, didMoveTo: to)
        }
        if let problem { throw problem }
        try result?.get()
    }

    private func read(_ url: URL) throws -> Data {
        var problem: NSError?
        var result: Result<Data, Error>?
        NSFileCoordinator().coordinate(readingItemAt: url, options: [], error: &problem) { url in
            result = Result { try Data(contentsOf: url) }
        }
        if let problem { throw problem }
        return try result?.get() ?? Data()
    }

    // MARK: - The server

    private func ask(_ path: String, _ method: String) async -> (Int, Data) {
        var allowed = CharacterSet.urlPathAllowed
        allowed.remove(charactersIn: "&#%+")
        guard let path = path.addingPercentEncoding(withAllowedCharacters: allowed),
            let url = URL(string: path, relativeTo: server)
        else { return (0, Data()) }
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
        request.httpMethod = method
        guard let (data, answer) = try? await URLSession.shared.data(for: request) else { return (0, Data()) }
        return ((answer as? HTTPURLResponse)?.statusCode ?? 0, data)
    }

    private func status(_ path: String) async -> Int { await ask(path, "PROPFIND").0 }

    private func content(_ path: String) async -> Data? {
        let (status, data) = await ask(path, "GET")
        return status == 200 ? data : nil
    }
}

/// For `simctl launch --console`.
func report(_ text: String) {
    FileHandle.standardError.write(Data("mountli: \(text)\n".utf8))
}
