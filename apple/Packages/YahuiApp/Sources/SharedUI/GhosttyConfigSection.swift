import AppState
import SwiftUI

/// Settings › Terminal › Ghostty config (Mac, iPad, iPhone): Ghostty config
/// entries, applied with Apply (⌘↩) after the settings above; under the box
/// the entries not applied, each with why. An entry for a setting above
/// moves its control, and moving the control rewrites the entry
/// (`TerminalPreferences.reconciled(with:)`); the box then shows the
/// rewrite unless it holds an edit not yet applied.
public struct GhosttyConfigSection: View {
    let settings: TerminalSettings
    /// Ghostty's messages for the lines it rejects, by line
    /// (`GhosttyRuntime.rejectedLines(in:)`).
    let check: (String) -> [Int: String]
    /// An edit not yet applied; nil: the box shows the applied text.
    @State private var draft: String?
    @State private var rejected: [Int: String] = [:]

    public init(settings: TerminalSettings, check: @escaping (String) -> [Int: String]) {
        self.settings = settings; self.check = check
    }

    public var body: some View {
        let applied = settings.value.ghosttyConfig
        let notApplied = GhosttyUserConfig.notApplied(applied, rejected: rejected)
        Section {
            TextEditor(text: Binding(get: { draft ?? applied }, set: { draft = $0 == applied ? nil : $0 }))
                .font(.system(.footnote, design: .monospaced))
                .frame(minHeight: 120)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .accessibilityIdentifier("settings.ghosttyConfig")
                .onAppear { rejected = check(GhosttyUserConfig.checkedText(applied)) }
                .onChange(of: applied) { _, new in rejected = check(GhosttyUserConfig.checkedText(new)) }
            HStack {
                Spacer()
                Button(L10n.t("settings.ghosttyConfigApply")) {
                    guard let d = draft else { return }
                    settings.value.ghosttyConfig = GhosttyUserConfig.plainQuotes(d)
                    draft = nil
                }
                .keyboardShortcut(.return, modifiers: .command)
                .disabled(draft == nil)
                .accessibilityIdentifier("settings.ghosttyConfigApply")
            }
        } header: {
            Text(L10n.t("settings.ghosttyConfig"))
        } footer: {
            if !notApplied.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text(L10n.t("settings.ghosttyConfigNotApplied"))
                    ForEach(notApplied) { n in
                        HStack(alignment: .firstTextBaseline, spacing: 8) {
                            Text(n.entry.text).font(.system(.footnote, design: .monospaced)).lineLimit(1).truncationMode(.middle)
                            Text(Self.words(n.reason)).foregroundStyle(.secondary)
                        }
                    }
                }
                .accessibilityIdentifier("settings.ghosttyConfigNotApplied")
            }
        }
    }

    static func words(_ r: GhosttyUserConfig.Reason) -> String {
        switch r {
        case .noEffect: L10n.t("settings.ghosttyConfigNoEffect")
        case .setByYahui: L10n.t("settings.ghosttyConfigSetByYahui")
        case .unknown: L10n.t("settings.ghosttyConfigUnknown")
        case .invalid(let message): message
        }
    }
}
