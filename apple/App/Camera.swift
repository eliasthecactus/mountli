import Photos
import UIKit

/// The photos and videos of this iPhone. `crates/system/src/photos.rs` decides which of them go where.
enum Camera {
    /// A copy of a photo, as Rust writes it down.
    struct File: Codable {
        struct Moment: Codable {
            var secs_since_epoch: UInt64
            var nanos_since_epoch: UInt32
        }

        var name: String
        var size: UInt64
        var taken: Moment
        var month: String
        var copy: String
    }

    /// What one photo consists of. What somebody has changed about it later is not a file of its own, so the location
    /// gets the original.
    private static let parts: [PHAssetResourceType] = [.photo, .alternatePhoto, .video, .pairedVideo, .audio]
    /// More than that is not copied at once, because it needs its space twice until the server has it.
    private static let most: UInt64 = 200 << 20
    /// Some have to come from iCloud first. One that takes longer does not keep the others waiting, and begins again the
    /// next time.
    private static let patience: TimeInterval = 10 * 60
    /// After this, no other one begins, so that Rust gets its answer in time.
    private static let enough: TimeInterval = 4 * 60

    /// Whether Mountli may see them. iOS asks a person only once, and after that, there are only the settings.
    static func sees(ask: Bool) async -> Bool {
        var status = PHPhotoLibrary.authorizationStatus(for: .readWrite)
        if ask, status == .notDetermined {
            status = await PHPhotoLibrary.requestAuthorization(for: .readWrite)
        } else if ask, status == .denied, let settings = URL(string: UIApplication.openSettingsURLString) {
            _ = await UIApplication.shared.open(settings)
        }
        return status == .authorized || status == .limited
    }

    /// The newest first, without screenshots, hidden photos and albums of others.
    static func all() -> [String] {
        let wish = PHFetchOptions()
        wish.sortDescriptors = [NSSortDescriptor(key: "creationDate", ascending: false)]
        wish.includeAssetSourceTypes = .typeUserLibrary
        // Without this, only the best picture of a burst would come. What somebody has hidden stays hidden.
        wish.includeAllBurstAssets = true
        var found: [String] = []
        PHAsset.fetchAssets(with: wish).enumerateObjects { photo, _, _ in
            if !photo.mediaSubtypes.contains(.photoScreenshot) { found.append(photo.localIdentifier) }
        }
        return found
    }

    /// Copies them to where the extension can read them, or only the first ones if they are large. A photo that cannot be
    /// read has no files.
    static func copy(_ photos: [String]) async throws -> [[File]] {
        guard let folder = Shared.folder?.appendingPathComponent("photos") else { throw CocoaError(.fileNoSuchFile) }
        // Something may be left over from the last time, if iOS has ended the app in the middle.
        try? FileManager.default.removeItem(at: folder)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var known: [String: PHAsset] = [:]
        let wish = PHFetchOptions()
        wish.includeAllBurstAssets = true
        PHAsset.fetchAssets(withLocalIdentifiers: photos, options: wish).enumerateObjects { photo, _, _ in
            known[photo.localIdentifier] = photo
        }
        let start = Date()
        var copied: [[File]] = []
        for photo in photos {
            if let asset = known[photo] { copied.append(await files(of: asset, in: folder)) } else { copied.append([]) }
            let size = copied.joined().reduce(0) { $0 + $1.size }
            if size >= most || Date().timeIntervalSince(start) > enough { break }
        }
        return copied
    }

    private static func files(of photo: PHAsset, in folder: URL) async -> [File] {
        let date = photo.creationDate ?? photo.modificationDate ?? Date()
        let form = DateFormatter()
        form.locale = Locale(identifier: "en_US_POSIX")
        form.dateFormat = "yyyy/MM"
        var files: [File] = []
        let end = Date() + patience
        for part in PHAssetResource.assetResources(for: photo) where parts.contains(part.type) {
            let copy = folder.appendingPathComponent(UUID().uuidString)
            do {
                try await write(part, to: copy, until: end)
                let size = try copy.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
                let taken = File.Moment(
                    secs_since_epoch: UInt64(max(0, date.timeIntervalSince1970)), nanos_since_epoch: 0)
                let name = part.originalFilename.replacingOccurrences(of: "/", with: "-")
                files.append(
                    File(
                        name: name.isEmpty ? "Photo" : name, size: UInt64(size), taken: taken,
                        month: form.string(from: date), copy: copy.path))
            } catch {
                // Half a photo would count as the whole one.
                for path in files.map(\.copy) + [copy.path] { try? FileManager.default.removeItem(atPath: path) }
                return []
            }
        }
        return files
    }

    private static func write(_ part: PHAssetResource, to file: URL, until end: Date) async throws {
        let options = PHAssetResourceRequestOptions()
        options.isNetworkAccessAllowed = true
        _ = try await withCheckedThrowingContinuation { answer in
            let once = Once(answer)
            PHAssetResourceManager.default().writeData(for: part, toFile: file, options: options) { error in
                once.done(error.map { .failure($0) } ?? .success(Data()))
            }
            DispatchQueue.global().asyncAfter(deadline: .now() + max(0, end.timeIntervalSinceNow)) {
                once.done(.failure(CocoaError(.userCancelled)))
            }
        }
    }
}
