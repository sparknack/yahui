import Foundation
import Observation

/// One toast: a symbol, one sentence, at most two text
/// buttons and a close button. Errors stay until dismissed; info dismisses
/// after 6 s, and hovering pauses the countdown.
public struct Toast: Identifiable, Sendable {
    public enum Level: Equatable, Sendable { case info, progress, error }

    public struct Action: Identifiable, Sendable {
        public enum Kind: String, Equatable, Sendable { case show, tryAgain, checkAgain, copyDetails, dismiss }
        public var kind: Kind
        public var title: String
        public var id: String { kind.rawValue }
        let perform: @MainActor @Sendable () -> Void

        public init(_ kind: Kind, perform: @escaping @MainActor @Sendable () -> Void) {
            self.kind = kind
            self.title = L10n.t("toast.action.\(kind.rawValue)")
            self.perform = perform
        }
    }

    public let id: Int
    /// Replaces an earlier toast with the same key (a command's toasts).
    public var key: String?
    public var level: Level
    public var message: String
    public var actions: [Action]
    /// When it dismisses itself (nil: stays until dismissed or while paused).
    public var dismissAt: Date?
    /// Time left while hovered (the countdown is paused).
    public var pausedRemaining: TimeInterval?
    /// What "Copy Details" copies (kind, target, command id, error code).
    public var details: String?

    public var isError: Bool { level == .error }
}

/// The window-level toast stack (bottom trailing, above sheets), at most three.
@MainActor @Observable public final class ToastCenter {
    public private(set) var toasts: [Toast] = []
    @ObservationIgnored private var nextId = 1
    @ObservationIgnored private let now: () -> Date
    /// What the "Copy Details" action writes to (the pasteboard in the app).
    @ObservationIgnored public var copy: (@MainActor (String) -> Void)?
    public static let infoDuration: TimeInterval = 6
    public static let maxCount = 3

    public init(now: @escaping () -> Date = Date.init) { self.now = now }

    /// Shows a toast (or replaces the one with the same key); returns its id.
    @discardableResult
    public func show(_ level: Toast.Level, _ message: String, key: String? = nil, actions: [Toast.Action] = [],
                     details: String? = nil) -> Int {
        var actions = actions
        if let details, copy != nil, actions.count < 2, level == .error {
            actions.append(Toast.Action(.copyDetails) { [weak self] in self?.copy?(details) })
        }
        let dismissAt: Date? = level == .info ? now().addingTimeInterval(Self.infoDuration) : nil
        if let key, let i = toasts.firstIndex(where: { $0.key == key }) {
            toasts[i].level = level
            toasts[i].message = message
            toasts[i].actions = Array(actions.prefix(2))
            toasts[i].dismissAt = dismissAt
            toasts[i].pausedRemaining = nil
            toasts[i].details = details
            return toasts[i].id
        }
        let id = nextId
        nextId += 1
        toasts.append(Toast(id: id, key: key, level: level, message: message, actions: Array(actions.prefix(2)),
                            dismissAt: dismissAt, pausedRemaining: nil, details: details))
        if toasts.count > Self.maxCount {
            // Drop the oldest non-error first, else the oldest.
            let drop = toasts.firstIndex { !$0.isError } ?? 0
            toasts.remove(at: drop)
        }
        return id
    }

    public func dismiss(_ id: Int) { toasts.removeAll { $0.id == id } }

    public func dismiss(key: String) { toasts.removeAll { $0.key == key } }

    /// Runs a toast button; every button but Copy Details also dismisses the toast.
    public func perform(_ action: Toast.Action, on id: Int) {
        if action.kind != .copyDetails { dismiss(id) }
        action.perform()
    }

    /// Hover pauses the countdown; leaving resumes it with the time that was left.
    public func hover(_ id: Int, _ inside: Bool) {
        guard let i = toasts.firstIndex(where: { $0.id == id }), toasts[i].level == .info else { return }
        if inside, let at = toasts[i].dismissAt {
            toasts[i].pausedRemaining = max(0, at.timeIntervalSince(now()))
            toasts[i].dismissAt = nil
        } else if !inside, let left = toasts[i].pausedRemaining {
            toasts[i].dismissAt = now().addingTimeInterval(max(1, left))
            toasts[i].pausedRemaining = nil
        }
    }

    /// Removes toasts whose time is up.
    public func expire(at date: Date? = nil) {
        let t = date ?? now()
        toasts.removeAll { ($0.dismissAt.map { $0 <= t }) ?? false }
    }

    public func toast(key: String) -> Toast? { toasts.first { $0.key == key } }
}
