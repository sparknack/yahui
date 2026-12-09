import AppState
import ChatHost
import DesignSystem
import SwiftUI

/// The inline rename field: the whole text selected, Return or a click
/// outside commits, Esc cancels; a spinner while submitting; a red ring and
/// a tooltip on `name_taken`.
public struct InlineRenameField: View {
    let model: AppModel
    let placeholder: String
    let font: Font
    @FocusState private var focused: Bool
    @State private var selected = false
    @Environment(\.theme) private var theme

    public init(model: AppModel, placeholder: String, font: Font) {
        self.model = model; self.placeholder = placeholder; self.font = font
    }

    public var body: some View {
        let r = model.dialogs.rename
        HStack(spacing: 4) {
            TextField(placeholder, text: Binding(get: { model.dialogs.rename?.draft ?? "" }, set: { model.editRename($0) }))
                .textFieldStyle(.plain)
                .font(font)
                .focused($focused)
                .disabled(r?.submitting == true)
                .onSubmit { Task { await model.commitRename() } }
                .onEscape { model.cancelRename() }
                .onChange(of: focused) { _, f in
                    if f, !selected {
                        // The whole label is selected once, when the field first has the
                        // focus (whenever that is), so that typing replaces it.
                        selected = true
                        DispatchQueue.main.async {
                            Platform.selectAllInFocusedField()
                            model.dialogs.renameFocused = true
                        }
                        return
                    }
                    model.dialogs.renameFocused = f
                    if !f, model.dialogs.rename?.submitting == false, model.dialogs.rename?.takenError == nil {
                        Task { await model.commitRename() }
                    }
                }
                // `name_taken`: the field takes the focus back so the name can be changed.
                .onChange(of: r?.takenError) { _, e in if e != nil { focused = true } }
                .padding(.horizontal, 3)
                .background(RoundedRectangle(cornerRadius: 4).fill(theme.color(.nativeHoverFill)))
                .overlay(RoundedRectangle(cornerRadius: 4)
                    .strokeBorder(theme.color(.danger), lineWidth: r?.takenError == nil ? 0 : 1.5))
                .help(r?.takenError ?? "")
            if r?.submitting == true { ProgressView().controlSize(.mini) }
        }
        // In a list row the field joins the window a moment after it appears
        // (on macOS 26 well after a second): ask for the focus until it has it
        // (up to 3 s); the label is selected when the focus arrives (above),
        // never in whatever else holds the focus meanwhile.
        .task {
            for _ in 0..<60 where !focused {
                focused = true
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
        .onDisappear { model.dialogs.renameFocused = false }

        .debugFrame("rename-field")
    }
}
