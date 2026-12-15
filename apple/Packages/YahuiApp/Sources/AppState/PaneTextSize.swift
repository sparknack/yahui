import Foundation

/// View › Increase, Decrease and Reset Text Size (⌘=, ⌘−, ⌘0), on the Mac and on the iPad with a hardware
/// keyboard: they act on the displayed tab's focused pane, by what it shows now. A chat changes the chat
/// text size of the window's chat plates (`AppPreferences.chatZoomPercent`: 10% a step within
/// `chatZoomRange`, Reset back to 100%); a terminal changes Settings › Terminal's font size (1 pt a step
/// within `TerminalPreferences.sizes`, Reset back to this device's default, `TerminalSettings.defaultFontSize`).
extension AppModel {
    /// Offered while the displayed tab has a focused pane.
    public var canChangePaneTextSize: Availability {
        textSizePane == nil ? .disabled(L10n.t("availability.noPane")) : .enabled
    }

    /// Runs Increase, Decrease or Reset Text Size on the focused pane; any other command does nothing.
    public func changePaneTextSize(_ command: ShortcutCommand) {
        let step: Int?
        switch command {
        case .increasePaneTextSize: step = 1
        case .decreasePaneTextSize: step = -1
        case .resetPaneTextSize: step = nil
        default: return
        }
        guard let pane = textSizePane else { return }
        if paneMode(pane.machineId, pane.paneId) == .chat {
            preferences.setChatZoomPercent(step.map { preferences.chatZoomPercent + $0 * 10 } ?? 100)
        } else {
            let range = TerminalPreferences.sizes
            let size = step.map { min(range.upperBound, max(range.lowerBound, terminalSettings.value.fontSize + Double($0))) }
                ?? terminalSettings.defaultFontSize
            guard terminalSettings.value.fontSize != size else { return }
            terminalSettings.value.fontSize = size
        }
    }

    /// The pane the text size commands act on: the displayed tab's focused pane.
    private var textSizePane: (machineId: String, paneId: String)? {
        guard let p = focusedPaneId, let m = window.selectedWorkspace?.machineId else { return nil }
        return (m, p)
    }
}
