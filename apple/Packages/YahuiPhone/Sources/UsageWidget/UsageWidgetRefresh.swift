import Foundation

/// The usage widget's background refresh (an app refresh task): the system wakes the app now and then; the app
/// connects, waits for one account usage reading newer than the file's, which the app's feed writes into the file
/// (reloading the widget), and ends within 20 s; then it asks for the next wake.
public enum UsageWidgetRefresh {
    /// The task's identifier: the first of the app's `BGTaskSchedulerPermittedIdentifiers` (apple/YahuiPhone/gen-project.py);
    /// nil in a build without it.
    public static var identifier: String? {
        (Bundle.main.object(forInfoDictionaryKey: "BGTaskSchedulerPermittedIdentifiers") as? [String])?.first
    }

    /// How long a wake waits for the reading: the task ends within 20 s, well inside the system's time for it.
    public static let limit: Duration = .seconds(18)

    /// The earliest next wake after one is asked for: half the time after which the widget shows a reading's age
    /// (`UsageWidgetTimeline.staleAfter`), so a wake the system grants on time keeps the reading fresh.
    public static let interval: TimeInterval = UsageWidgetTimeline.staleAfter / 2

    /// The newest reading time of a snapshot.
    public static func newest(_ s: UsageSnapshot) -> Date? { s.providers.compactMap(\.readAt).max() }

    /// The first snapshot `writes` gives that holds a reading newer than `before` (nil: any reading), within `limit`;
    /// nil when none came in that time or the writes ended.
    public static func reading(in writes: AsyncStream<UsageSnapshot>, newerThan before: Date?, limit: Duration) async -> UsageSnapshot? {
        await withTaskGroup(of: UsageSnapshot?.self) { group in
            group.addTask {
                for await s in writes {
                    if let t = newest(s), before.map({ t > $0 }) ?? true { return s }
                }
                return nil
            }
            group.addTask {
                try? await Task.sleep(for: limit)
                return nil
            }
            let first = await group.next() ?? nil
            group.cancelAll()
            return first
        }
    }
}
