import BackgroundTasks
import FileProvider
import UIKit

/// Sends what is left, and brings new photos, when nobody has Mountli or one of its folders open. Only iOS decides when. The short task comes
/// more often and has half a minute, the long one comes when nobody needs the iPhone, mostly while it charges.
enum Later {
    private static let short = "ch.benavo.mountli.soon"
    private static let long = "ch.benavo.mountli.rest"
    private static var photos: () -> Bool = { true }

    /// iOS only takes this before the app has started.
    static func begin(_ photos: @escaping () -> Bool) {
        Later.photos = photos
        for name in [short, long] {
            BGTaskScheduler.shared.register(forTaskWithIdentifier: name, using: nil) { task in
                plan()
                let work = Task {
                    let sent = await send()
                    let brought = await bring()
                    let done = sent && brought
                    if !Task.isCancelled { task.setTaskCompleted(success: done) }
                }
                task.expirationHandler = {
                    work.cancel()
                    task.setTaskCompleted(success: false)
                }
            }
        }
        NotificationCenter.default.addObserver(
            forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: nil
        ) { _ in plan() }
        NotificationCenter.default.addObserver(
            forName: UIApplication.didBecomeActiveNotification, object: nil, queue: nil
        ) { _ in Task { await bring() } }
    }

    @discardableResult private static func bring() async -> Bool {
        await withCheckedContinuation { answer in
            DispatchQueue.global(qos: .utility).async { answer.resume(returning: photos()) }
        }
    }

    /// Each of them happens once, so the next one has to be ordered every time. Somebody may have switched this off in
    /// the settings of the iPhone, and then everything waits for the Files app as before.
    private static func plan() {
        let rest = BGProcessingTaskRequest(identifier: long)
        rest.requiresNetworkConnectivity = true
        for request in [BGAppRefreshTaskRequest(identifier: short), rest] {
            try? BGTaskScheduler.shared.submit(request)
        }
    }

    /// All folders at the same time. A server that is away must not keep the others waiting.
    private static func send() async -> Bool {
        guard let domains = try? await NSFileProviderManager.domains() else { return false }
        return await withTaskGroup(of: Bool.self) { folders in
            for domain in domains {
                folders.addTask { await Desk.finish(domain.identifier.rawValue) }
            }
            return await folders.reduce(true) { $0 && $1 }
        }
    }
}
