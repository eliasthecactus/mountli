import Foundation

/// What the app tells the extension. The two are separate programs that share one folder, the app group.
enum Shared {
    private static let defaults: UserDefaults? = {
        (Bundle.main.object(forInfoDictionaryKey: "MountliGroup") as? String).flatMap(UserDefaults.init(suiteName:))
    }()

    static func address(of domain: String) -> String? {
        defaults?.string(forKey: domain)
    }

    static func set(address: String?, of domain: String) {
        defaults?.set(address, forKey: domain)
    }
}
