#if os(macOS)
import AppKit
#endif
import AppState
import Foundation
import Observation
import PaneLayout

/// The Settings › Shortcuts field that is recording, and the key monitor
/// that makes every key press its own while it records.
///
/// The field used SwiftUI's `onKeyPress`, which sees a key only after AppKit
/// has offered it to the main menu as a key equivalent: ⌘T still made a new
/// tab, and the field never saw it. A local key monitor
/// runs before any key equivalent, menu, alias or terminal: while a field
/// records, it takes each key press and nothing else sees it. Escape cancels,
/// Delete clears; a click anywhere, the window closing or another key
/// window ends the recording (the click goes on).
@MainActor @Observable public final class ShortcutRecording {
    public static let shared = ShortcutRecording()

    /// A conflict waiting for the user ("Move ⌘T to New Workspace?").
    public struct Conflict: Equatable {
        public let chord: KeyChord
        public let command: ShortcutCommand
        public let other: ShortcutCommand
    }

    /// The command whose field records.
    public private(set) var command: ShortcutCommand?
    /// The conflict alert's subject (Settings shows it; the state dump reads it).
    public var conflict: Conflict?
    /// The last recording's outcome (diagnostics).
    public private(set) var last: String = ""

    @ObservationIgnored private var monitor: Any?
    @ObservationIgnored private var closeObserver: NSObjectProtocol?
    #if os(macOS)
    @ObservationIgnored private weak var window: NSWindow?
    #endif
    @ObservationIgnored private var done: ((ShortcutRecordingOutcome) -> Void)?

    public var isRecording: Bool { command != nil }

    #if os(macOS)
    /// Starts recording in the key window (Settings).
    public func begin(_ command: ShortcutCommand, done: @escaping (ShortcutRecordingOutcome) -> Void) {
        begin(command, in: NSApp.keyWindow, done: done)
    }

    /// Starts recording for `command` in `window` (the Settings window);
    /// `done` gets `.record`, `.clear` or `.cancel` once.
    public func begin(_ command: ShortcutCommand, in window: NSWindow?, done: @escaping (ShortcutRecordingOutcome) -> Void) {
        finish(.cancel)
        self.command = command
        self.window = window
        self.done = done
        DebugFrames.shared.event("shortcut-record start \(command.rawValue)")
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] event in
            // NSEvent is not Sendable: the main actor decides, the event stays here.
            let take = MainActor.assumeIsolated { self?.takes(event) ?? false }
            return take ? nil : event
        }
        if let window {
            closeObserver = NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: window, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.finish(.cancel) }
            }
        }
    }

    #else
    /// iPad: recording a hardware-keyboard chord is not built (custom
    /// hardware shortcuts are out of scope there); the page lists the
    /// shortcuts and can reset them.
    public func begin(_ command: ShortcutCommand, done: @escaping (ShortcutRecordingOutcome) -> Void) {}
    #endif

    /// Ends a recording without a change (the page went away).
    public func cancel() { finish(.cancel) }

    #if os(macOS)
    /// Whether the recording takes `event` (nothing else then sees it).
    private func takes(_ event: NSEvent) -> Bool {
        guard isRecording else { return false }
        guard event.type == .keyDown else {
            // A click ends the recording; the click itself goes on (on the
            // field it starts a new one).
            finish(.cancel)
            return false
        }
        if let w = window, event.window !== w {
            // Keys for another window (the main window became key): not ours.
            finish(.cancel)
            return false
        }
        if event.isARepeat { return true }
        let outcome = ShortcutRecordingOutcome(KeyChord(event: event))
        if outcome != .ignore { finish(outcome) }
        return true
    }
    #endif

    private func finish(_ outcome: ShortcutRecordingOutcome) {
        guard let command else { return }
        #if os(macOS)
        if let monitor { NSEvent.removeMonitor(monitor) }
        #endif
        if let closeObserver { NotificationCenter.default.removeObserver(closeObserver) }
        monitor = nil
        closeObserver = nil
        let d = done
        done = nil
        #if os(macOS)
        window = nil
        #endif
        self.command = nil
        last = "\(command.rawValue) " + Self.word(outcome)
        DebugFrames.shared.event("shortcut-record \(last)")
        d?(outcome)
    }

    static func word(_ o: ShortcutRecordingOutcome) -> String {
        switch o {
        case .record(let c): "record \(c.display)"
        case .clear: "clear"
        case .cancel: "cancel"
        case .ignore: "ignore"
        }
    }
}
