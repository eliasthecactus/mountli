import FileProvider

/// What the app and the extension share. They are separate programs with one folder in common, the app group.
enum Shared {
    static let group = Bundle.main.object(forInfoDictionaryKey: "MountliGroup") as? String
    static let folder: URL? = group.flatMap {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: $0)
    }

    #if os(iOS)
    /// An iPhone has no app in the background, so the extension reads itself where the files are.
    struct Place: Codable, Equatable {
        /// What the app knows about the server, as Mountli writes it down.
        var target: String
        var secrets: String
        var readOnly = false
        /// Names that are never uploaded. Mountli 0.1 has written nothing about them.
        var never: [String]? = nil
        /// No content goes over mobile data, unless somebody asks for it. Nothing for the same reason.
        var saveMoney: Bool? = nil
    }

    /// The name under which the app finds the extension.
    static let window = NSFileProviderServiceName("ch.benavo.mountli.window")

    /// Locations that were removed, and whose files the extension may still have.
    static var gone: [String] {
        get { group.flatMap(UserDefaults.init)?.stringArray(forKey: "gone") ?? [] }
        set { group.flatMap(UserDefaults.init)?.set(newValue, forKey: "gone") }
    }

    /// The keychain that only Mountli's own programs can read.
    private static func query(_ domain: String) -> [CFString: Any] {
        var query: [CFString: Any] = [
            kSecClass: kSecClassGenericPassword, kSecAttrService: "ch.benavo.mountli.places", kSecAttrAccount: domain,
            kSecUseDataProtectionKeychain: true,
        ]
        query[kSecAttrAccessGroup] = group
        return query
    }

    private static func check(_ status: OSStatus) throws {
        if status != errSecSuccess { throw NSError(domain: NSOSStatusErrorDomain, code: Int(status)) }
    }

    /// Nothing if nobody has put it there. Before the phone is unlocked for the first time, this is an error.
    static func place(of domain: String) throws -> Place? {
        var found: CFTypeRef?
        let query = query(domain).merging([kSecReturnData: true]) { $1 }
        let status = SecItemCopyMatching(query as CFDictionary, &found)
        if status == errSecItemNotFound { return nil }
        try check(status)
        return try (found as? Data).map { try JSONDecoder().decode(Place.self, from: $0) }
    }

    static func set(_ place: Place?, of domain: String) throws {
        let query = query(domain)
        guard let place else {
            let status = SecItemDelete(query as CFDictionary)
            return status == errSecItemNotFound ? () : try check(status)
        }
        let new: [CFString: Any] = [
            kSecValueData: try JSONEncoder().encode(place),
            // The Files app also works in the background, and the login stays on this phone.
            kSecAttrAccessible: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        let status = SecItemUpdate(query as CFDictionary, new as CFDictionary)
        if status != errSecItemNotFound { return try check(status) }
        try check(SecItemAdd(query.merging(new) { $1 } as CFDictionary, nil))
    }
    #endif
}

#if os(iOS)
/// What the app asks the extension.
@objc protocol Window {
    /// Both are JSON, see `crates/files/src/wish.rs`.
    func ask(_ wish: Data, reply: @escaping (Data) -> Void)
    /// The settings of the location have changed.
    func renew(reply: @escaping () -> Void)
    /// The location is removed, with everything that is on this device.
    func forget(reply: @escaping () -> Void)
}
#endif
