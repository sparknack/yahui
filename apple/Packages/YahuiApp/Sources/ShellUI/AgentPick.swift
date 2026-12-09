#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import ChatHost
import DesignSystem
import PaneLayout
import SwiftUI

// The agent choice (protocol/agent-launch.md): the tiles (Settings › Agents ∩
// the runtime's launchers, AgentChoice) and the YOLO row, in the sheet of New
// Tab, Split Right / Down and Start Agent…, and as the Agent row of New
// Workspace and New Worktree. The choice itself is AgentPick (AppState).

/// The tiles and the YOLO row. YOLO is greyed for an agent without YOLO
/// arguments (its small text shows them otherwise) and left out for Shell,
/// keeping its height.
struct AgentTilesRow: View {
    let tiles: [AgentTile]
    let selected: AgentTile?
    let yoloOn: Bool
    let select: (String) -> Void
    let toggleYolo: () -> Void
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout
    private static let columns = 7

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 6), count: Self.columns), spacing: 6) {
                ForEach(tiles) { t in
                    AgentTileButton(tile: t, selected: t.id == selected?.id) { select(t.id) }
                }
            }
            yolo
        }
    }

    @ViewBuilder private var yolo: some View {
        let tile = selected
        let shown = tile.map { !$0.isShell } ?? false
        let enabled = tile?.hasYolo ?? false
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Toggle(isOn: Binding(get: { yoloOn }, set: { _ in toggleYolo() })) {
                Text(L10n.t("sheet.agentPick.yolo")).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeText))
            }
            #if os(macOS)
            .toggleStyle(.checkbox)
            #endif
            .fixedSize()
            Text(tile?.yoloArgs.joined(separator: " ") ?? "")
                .font(.yahui(.macCaptionMono)).foregroundStyle(theme.color(.nativeSecondary))
                .lineLimit(1).truncationMode(.middle)
        }
        .disabled(!enabled)
        .opacity(shown ? (enabled ? 1 : 0.4) : 0)
        .accessibilityHidden(!shown)
        .debugFrame("agent-yolo")
    }
}

/// One tile: the agent's mark (Shell: the terminal symbol) over its name;
/// selected: accent fill and a 1.5 pt accent outline.
private struct AgentTileButton: View {
    let tile: AgentTile
    let selected: Bool
    let action: () -> Void
    @State private var hovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.agentChoice, style: .continuous)
        Button(action: action) {
            VStack(spacing: 5) {
                AgentMark(kind: tile.isShell ? nil : tile.id, size: 22, tint: .nativeText)
                Text(tile.name).font(.yahui(.macCaption)).fontWeight(selected ? .semibold : .regular)
                    .foregroundStyle(theme.color(.nativeText)).lineLimit(1).minimumScaleFactor(0.8)
            }
            .frame(maxWidth: .infinity)
            .padding(.vertical, 10).padding(.horizontal, 2)
            .background {
                shape.fill(selected ? theme.color(.nativeAccent).opacity(DesignTokens.Opacity.agentChoiceSelectedFill)
                                    : Color.primary.opacity(hovered ? DesignTokens.Opacity.agentChoiceFill * 2 : DesignTokens.Opacity.agentChoiceFill))
            }
            .overlay {
                shape.strokeBorder(selected ? theme.color(.nativeAccent) : Color.primary.opacity(DesignTokens.Opacity.agentChoiceStroke),
                                   lineWidth: selected ? 1.5 : 1)
            }
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .accessibilityLabel(tile.name)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .debugFrame("agent-tile:\(tile.id)")
    }
}

/// New Tab, Split Right / Down, Start Agent…: the machine and folder the
/// terminal opens on (read only), the tiles and YOLO, Cancel · Create.
/// ← / → pick a tile, Space ticks YOLO, Return creates, Esc cancels.
struct AgentPickSheet: View {
    let model: AppModel
    @FocusState private var focused: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        if let f = model.dialogs.agentPick {
            let tiles = model.agentPickTiles(f)
            let last = model.lastUsedTile(f.machineId)
            let selected = f.pick.selected(in: tiles, lastUsed: last)
            let yoloOn = selected.map { f.pick.yoloOn($0, settings: model.launches.settings) } ?? false
            CompactSheet(title: f.title, primary: L10n.t(f.offersShell ? "sheet.agentPick.create" : "sheet.agentPick.start"),
                         submitting: f.submitting, disabledReason: selected == nil ? L10n.t("reason.notSupported") : nil,
                         formError: f.formError,
                         cancel: { model.cancelAgentPick() }, submit: { Task { await model.submitAgentPick() } }) {
                whereRow(f)
                AgentTilesRow(tiles: tiles, selected: selected, yoloOn: yoloOn,
                              select: { model.selectAgentPick($0) }, toggleYolo: { model.toggleAgentPickYolo() })
                    .focusable()
                    .focused($focused)
                    .focusEffectDisabled()
                    .onKeyPress(.leftArrow) { model.moveAgentPick(-1); return .handled }
                    .onKeyPress(.rightArrow) { model.moveAgentPick(1); return .handled }
                    .onKeyPress(.space) { model.toggleAgentPickYolo(); return .handled }
            }
            .onAppear { focused = true }
            .debugFrame("agent-pick")
        }
    }

    private func whereRow(_ f: AgentPickForm) -> some View {
        HStack(spacing: 8) {
            Image(systemName: "desktopcomputer").foregroundStyle(theme.color(.nativeSecondary))
            Text(model.machineLabel(f.machineId)).foregroundStyle(theme.color(.nativeText))
            if let folder = f.folder {
                Divider().frame(height: 14)
                Image(systemName: "folder").foregroundStyle(theme.color(.nativeSecondary))
                Text(folder).font(.yahui(.macCaptionMono)).foregroundStyle(theme.color(.nativeText))
                    .lineLimit(1).truncationMode(.middle)
            }
        }
        .font(.yahui(.macCaption))
        .debugFrame("agent-pick-where")
    }
}
