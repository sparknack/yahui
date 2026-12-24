import AppState
import Foundation
import SwiftUI

/// The chat settings a ZeroKit chat draws by (Settings › Appearance › Chat), as every host passes them: read from the
/// preferences in the host's view body, so a change in Settings reaches an open chat.
public struct ZeroKitChatSettings: Equatable, Sendable {
    public var showMessageTimes = false
    public var showCopyFinal = false
    public var showUnrenderable = false
    public var showHooks = false
    public var dimCompacted = true
    public var autoDismissTasks = false
    /// The column's measure (Settings › Appearance › Message width); nil: as the host sets it.
    public var messageWidth: MessageWidth?

    public init() {}

    @MainActor public init(_ preferences: AppPreferences) {
        showMessageTimes = preferences.showMessageTimes
        showCopyFinal = preferences.showCopyFinal
        showUnrenderable = preferences.showUnrenderable
        showHooks = preferences.showHooks
        dimCompacted = preferences.dimCompacted
        autoDismissTasks = preferences.autoDismissTasks
        messageWidth = preferences.messageWidth
    }

    /// A document read in a chat's view (a plan): drawn by none of the conversation's settings.
    public static let document: ZeroKitChatSettings = {
        var s = ZeroKitChatSettings()
        s.dimCompacted = false
        return s
    }()

    /// A sub-agent's conversation shows no task strip: nothing of it is dismissed.
    public var forSubagent: ZeroKitChatSettings {
        var s = self
        s.autoDismissTasks = false
        return s
    }

    /// Sets them on `controller`, after its session is attached (dismissing finished tasks reads the conversation);
    /// true when one that changes what is drawn changed.
    @MainActor @discardableResult
    func apply(to controller: ZeroKitChatController) -> Bool {
        let changed = controller.showMessageTimes != showMessageTimes || controller.showCopyFinal != showCopyFinal
            || controller.showUnrenderable != showUnrenderable || controller.showHooks != showHooks
            || controller.dimCompacted != dimCompacted || messageWidth.map { $0 != controller.messageWidth } == true
        controller.showMessageTimes = showMessageTimes
        controller.showCopyFinal = showCopyFinal
        controller.showUnrenderable = showUnrenderable
        controller.showHooks = showHooks
        controller.dimCompacted = dimCompacted
        controller.autoDismissTasks = autoDismissTasks
        if let messageWidth { controller.messageWidth = messageWidth }
        return changed
    }
}

extension EnvironmentValues {
    /// Whether the content is drawn on screen: false for a plate the grid does not draw (hidden over the keyboard, a
    /// drop landing) or content its plate has no room for. A chat's canvas draws no frame meanwhile.
    @Entry public var canvasDrawn = true
}
