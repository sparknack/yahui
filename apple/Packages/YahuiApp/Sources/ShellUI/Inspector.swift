import AppState
import DesignSystem
import PaneLayout
import SwiftUI
import TerminalSession

/// The inspector column: Info · Files · Changes; Directory and Branch offer Copy on hover.
/// Unknown values are left out. Ported from the old app's Inspector / InspectorInfo.
///
/// The panel is the column's own: the system draws the inspector column as a glass panel from
/// the window's top to its bottom, and the content fills it, nothing of ours drawn over it (a
/// plate inside it showed a second edge). Like the sidebar it reaches under the titlebar: its
/// top strip moves the window and holds one row on the tab row's line (`PanelTopStrip`):
/// Info · Files · Changes in a Liquid Glass tab group, then Hide Inspector, the round glass
/// button the tab bar shows as Show Inspector at the same place while the inspector is hidden.
/// The tab content sits under the strip.
struct InspectorView: View {
    let shell: Shell
    @Environment(\.theme) private var theme

    private var model: AppModel { shell.model }

    var body: some View {
        let _ = PerfProbe.count("InspectorView")
        // The Changes tab's count: the uncommitted files (none shown at 0, even when the branch has changes).
        let count = shell.changes?.status.map { Int($0.counts.uncommitted) } ?? 0
        let hide = L10n.t("menu.hideInspector")
        VStack(spacing: 0) {
            // Info · Files · Changes (the file panel's narrow width; docs/01-overview/01.04, 01.05).
            switch model.filePanel.sidebarTab {
            case .files: FileTreePane(shell: shell)
            case .changes: ChangesPane(shell: shell)
            case .info: info
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        // Below the titlebar, not under it: windowed the safe area keeps the content under the
        // strip; in full screen (no titlebar) the strip's height does.
        .padding(.top, shell.windowFullScreen ? DesignTokens.Layout.macSidebarInset + DesignTokens.Layout.macTabCapsuleHeight : 0)
        .modifier(PanelTopStrip(shell: shell, id: "inspector-drag-strip", alignment: .topTrailing) {
            // SwiftUI buttons above the strip's drag area take their clicks in the title bar's band
            // (the old AppKit segmented control there did not: AppKit's titlebar took them).
            GlassEffectContainer(spacing: DesignTokens.Layout.macTabbarSpacing) {
                HStack(spacing: DesignTokens.Layout.macTabbarSpacing) {
                    InspectorTabGroup(selected: model.filePanel.sidebarTab, changes: count) {
                        model.filePanel.sidebarTab = $0; shell.syncFiles()
                    }
                    RoundGlassButton(systemImage: "sidebar.right", label: hide, id: "toggle-inspector") {
                        model.window.inspectorVisible = false
                    }
                    .help([hide, model.shortcuts.chord(.toggleInspector)?.display].compactMap { $0 }.joined(separator: " "))
                }
            }
            // The row's frame is the tab group and Hide Inspector, not the insets around them (the strip
            // adds the trailing one outside it, like the tab bar's padding around its glass).
            .debugFrame("inspector-tabs")
            .padding(.leading, DesignTokens.Layout.macSidebarInset)
        })
        .debugFrame("inspector")
    }

    @ViewBuilder private var info: some View {
        if let tab = model.displayedTab, let c = model.displayedCatalog {
            let paneId = model.window.focusedPane(in: tab)
            let pane = paneId.flatMap { c.pane($0) }
            let term = pane?.terminalId.flatMap { c.terminal($0) }
            let mark = StatusMark.aggregate(term.map { [$0] } ?? [])
            let m = model.window.selectedWorkspace?.machineId ?? ""
            Form {
                Section(L10n.t("inspector.pane")) {
                    InspectorRow(L10n.t("inspector.title"), value: pane?.title ?? term?.label)
                    InspectorRow(L10n.t("inspector.agent"), value: term?.agentName ?? term?.agentKind.map { L10n.agentName($0) })
                    InspectorRow(L10n.t("inspector.status"), value: [mark?.text, term?.statusReason].compactMap { $0 }.joined(separator: " · "))
                    // Shown under ~ like the plate header; Copy copies the full path.
                    InspectorRow(L10n.t("inspector.directory"), value: term?.cwd.map { model.displayPath($0, machineId: m) },
                                 copyValue: term?.cwd)
                }
                Section(L10n.t("inspector.location")) {
                    InspectorRow(L10n.t("inspector.machine"), value: model.selectedMachine?.label)
                    InspectorRow(L10n.t("inspector.runtime"), value: model.selectedRuntime?.displayName)
                    InspectorRow(L10n.t("inspector.workspace"), value: model.selectedWorkspace?.label)
                    InspectorRow(L10n.t("inspector.branch"), value: model.selectedWorkspace?.branch, copyable: true)
                    InspectorRow(L10n.t("inspector.tab"), value: tab.label)
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .font(.yahui(.macBody))
        } else if let row = model.selectedRow, let m = row.machineId, model.catalog.catalog(m) == nil,
                  model.connection.machines.first(where: { $0.id == m })?.reachable != true {
            // Inspector empty states (overview): nothing cached for an offline machine.
            InspectorEmptyLine(text: L10n.t("inspector.empty.machineOffline", model.machineLabel(m)))
        } else if let row = model.selectedRow {
            let ws = row.kind == .workspace ? model.selectedWorkspace : nil
            let m = row.machineId ?? ""
            Form {
                Section(L10n.t("inspector.kind.\(row.kind.rawValue)")) {
                    InspectorRow(L10n.t("inspector.name"), value: row.title)
                    if ws != nil {
                        // A workspace (project) selection: Name, Machine, Branch, Directory, Catalog.
                        InspectorRow(L10n.t("inspector.machine"), value: model.selectedMachine?.label)
                        InspectorRow(L10n.t("inspector.branch"), value: ws?.branch, copyable: true)
                        let dir = ws?.checkoutPath ?? ws?.folder
                        InspectorRow(L10n.t("inspector.directory"), value: dir.map { model.displayPath($0, machineId: m) }, copyValue: dir)
                        InspectorRow(L10n.t("inspector.catalog"),
                                     value: L10n.t(model.catalog.catalog(m)?.stale == true ? "inspector.catalogUpdating" : "inspector.catalogCurrent"))
                    } else {
                        InspectorRow(L10n.t("inspector.backend"), value: row.backend)
                        InspectorRow(L10n.t("inspector.state"), value: row.upgradeRequired ? L10n.t("inspector.needsUpgrade")
                                     : !row.reachable ? L10n.t("inspector.offline") : row.stale ? L10n.t("inspector.catalogUpdating") : nil)
                    }
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .font(.yahui(.macBody))
        } else {
            InspectorEmptyLine(text: L10n.t("inspector.empty.noPane"))
        }
    }
}

/// Info · Files · Changes: one Liquid Glass capsule like the tab bar's, the selected tab drawn
/// like the selected tab there. It takes the row's width.
private struct InspectorTabGroup: View {
    let selected: SidebarTab
    /// The Changes tab's count.
    let changes: Int
    let select: (SidebarTab) -> Void
    @State private var hovered: SidebarTab?
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        HStack(spacing: 0) {
            ForEach(SidebarTab.allCases, id: \.self) { tab in
                let on = tab == selected
                Button { select(tab) } label: {
                    Text(tab.title(changes: changes))
                        .font(.yahui(on ? .macTabLabelSelected : .macTabLabel))
                        .foregroundStyle(theme.color(on ? .nativeText : .nativeSecondary))
                        .lineLimit(1)
                        .padding(.horizontal, 6)
                        .frame(maxWidth: .infinity)
                        .frame(height: Platform.touch(Layout.macTabHeight, pad: 36))
                        .background {
                            if on {
                                Color.clear.yahuiSurface(.tabSelected, in: Capsule()).yahuiShadow(.tabSelected)
                            } else if hovered == tab {
                                Capsule().fill(theme.color(.nativeHoverFill))
                            }
                        }
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .onHover { h in
                    withAnimation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durInstant)) {
                        hovered = h ? tab : (hovered == tab ? nil : hovered)
                    }
                }
                .accessibilityAddTraits(on ? .isSelected : [])
                .debugFrame("inspector-tab:\(tab.rawValue)")
            }
        }
        .padding(Layout.macTabCapsulePadding)
        .frame(maxWidth: .infinity)
        .frame(height: Platform.touch(Layout.macTabCapsuleHeight))
        .yahuiSurface(.tabCapsule, in: Capsule())
        .accessibilityElement(children: .contain)
        .debugFrame("inspector-tab-group")
    }
}

/// An inspector empty state (overview › Inspector empty states): one quiet
/// line in the middle of the plate, secondary, no icon.
private struct InspectorEmptyLine: View {
    let text: String
    @Environment(\.theme) private var theme

    var body: some View {
        Text(text)
            .font(.yahui(.macBody))
            .foregroundStyle(theme.color(.nativeSecondary))
            .multilineTextAlignment(.center)
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .debugFrame("inspector-empty")
    }
}

private struct InspectorRow: View {
    let title: String
    let value: String?
    var copyable = false
    /// What Copy copies when it differs from the shown value (a full path shown under ~).
    var copyValue: String?
    @State private var hovered = false
    @Environment(\.theme) private var theme

    init(_ title: String, value: String?, copyable: Bool = false, copyValue: String? = nil) {
        self.title = title; self.value = value; self.copyable = copyable || copyValue != nil; self.copyValue = copyValue
    }

    var body: some View {
        if let value, !value.isEmpty {
            LabeledContent(title) {
                HStack(spacing: 6) {
                    Text(value).foregroundStyle(theme.color(.nativeSecondary)).textSelection(.enabled).lineLimit(2)
                        .truncationMode(.middle)
                    if copyable && hovered {
                        Button(L10n.t("inspector.copy")) {
                            Platform.copy(copyValue ?? value)
                        }
                        .linkButtonStyle()
                        .controlSize(.small)
                        .debugFrame("inspector-copy:\(title)")
                    }
                }
            }
            .onHover { hovered = $0 }
        }
    }
}
