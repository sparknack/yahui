#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import SharedUI
import SwiftUI

// The agent choice on iPhone and iPad (protocol/agent-launch.md): the same
// choice as the Mac's AgentPickSheet (AgentPickForm and AgentPick in
// AppState), drawn for touch. The iPhone shows it at the medium detent (the
// system's glass sheet), the iPad as a form sheet with the tiles in one row.

/// New Tab, Split Right / Down, Start Agent…: the machine and folder the
/// terminal opens on (read only), the tiles, YOLO, and Create. ✕ or a swipe
/// down cancels. A hardware keyboard: ← / → pick a tile, Space switches YOLO,
/// Return creates, Esc cancels.
public struct AgentPickTouchSheet: View {
    let model: AppModel
    /// The form the sheet was presented with: shown while the sheet goes away (the model's is nil then).
    let form: AgentPickForm
    /// The iPad's form sheet: the tiles in one row.
    let wide: Bool
    @Environment(\.theme) private var theme

    public init(model: AppModel, form: AgentPickForm, wide: Bool) {
        self.model = model; self.form = form; self.wide = wide
    }

    public var body: some View {
        let f = model.dialogs.agentPick ?? form
        let tiles = model.agentPickTiles(f)
        let selected = f.pick.selected(in: tiles, lastUsed: model.lastUsedTile(f.machineId))
        NavigationStack {
            ScrollView {
                VStack(spacing: 12) {
                    whereBox(f)
                    AgentTilesTouch(tiles: tiles, selected: selected, columns: wide ? 7 : 4,
                                    yoloOn: selected.map { f.pick.yoloOn($0, settings: model.launches.settings) } ?? false,
                                    enabled: !f.submitting,
                                    select: { model.selectAgentPick($0) }, toggleYolo: { model.toggleAgentPickYolo() })
                    if let e = f.formError {
                        Text(e).font(.footnote).foregroundStyle(theme.color(.danger)).frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 4)
            }
            .scrollBounceBehavior(.basedOnSize)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                create(f, enabled: selected != nil).padding(.horizontal, 16).padding(.vertical, 12)
            }
            .navigationTitle(f.title)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(role: .close) { model.cancelAgentPick() }
                        .accessibilityIdentifier("agentPick.close")
                }
            }
            .background { keys }
        }
        .touchSheet(swipe: .rule(submitting: f.submitting, edited: false)) { model.cancelAgentPick() }
    }

    /// Where the terminal opens: the machine, and the folder when known.
    private func whereBox(_ f: AgentPickForm) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Label {
                Text(model.machineName(f.machineId)).foregroundStyle(theme.color(.text))
            } icon: {
                Image(systemName: "desktopcomputer").foregroundStyle(theme.color(.secondary))
            }
            if let folder = f.folder {
                Label {
                    Text(folder).font(.footnote.monospaced()).foregroundStyle(theme.color(.text))
                        .lineLimit(1).truncationMode(.middle)
                } icon: {
                    Image(systemName: "folder").foregroundStyle(theme.color(.secondary))
                }
            }
        }
        .font(.subheadline)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(Self.box.fill(theme.color(.text).opacity(0.05)))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("agentPick.where")
    }

    private func create(_ f: AgentPickForm, enabled: Bool) -> some View {
        Button {
            Task { await model.submitAgentPick() }
        } label: {
            Text(L10n.t(f.offersShell ? "sheet.agentPick.create" : "sheet.agentPick.start"))
                .font(.body.weight(.semibold))
                .foregroundStyle(theme.color(.nativeCanvas))
                .frame(maxWidth: .infinity, minHeight: 34)
        }
        .buttonStyle(.glassProminent)
        .controlSize(.large)
        .tint(theme.color(.text))
        .disabled(!enabled || f.submitting)
        .keyboardShortcut(.defaultAction)
        .accessibilityIdentifier("agentPick.create")
    }

    /// The hardware keyboard's ← / → and Space (Return is on Create; Esc and ⌘. on the sheet).
    private var keys: some View {
        ZStack {
            Button("") { model.moveAgentPick(-1) }.keyboardShortcut(.leftArrow, modifiers: [])
            Button("") { model.moveAgentPick(1) }.keyboardShortcut(.rightArrow, modifiers: [])
            Button("") { model.toggleAgentPickYolo() }.keyboardShortcut(.space, modifiers: [])
        }
        .opacity(0)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private static var box: RoundedRectangle { RoundedRectangle(cornerRadius: 18, style: .continuous) }
}

/// The agent tiles and the YOLO row of every touch form that starts an agent (the agent choice,
/// New Workspace, New Worktree): a row of tiles, the chosen one ringed in `link`; YOLO with its
/// arguments in small type, greyed with the reason for an agent without them, left out for Shell
/// (keeping its height).
struct AgentTilesTouch: View {
    let tiles: [AgentTile]
    let selected: AgentTile?
    /// Tiles a row; fewer tiles fill the row.
    let columns: Int
    let yoloOn: Bool
    var enabled = true
    let select: (String) -> Void
    let toggleYolo: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(spacing: 12) {
            let n = max(1, min(tiles.count, columns))
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: n), spacing: 8) {
                ForEach(tiles) { t in
                    TouchTile(tile: t, selected: t.id == selected?.id) { select(t.id) }
                }
            }
            yolo
        }
        .disabled(!enabled)
    }

    private var yolo: some View {
        let shown = selected.map { !$0.isShell } ?? false
        let on = selected?.hasYolo ?? false
        let args = selected?.yoloArgs.joined(separator: " ") ?? ""
        let line = on ? args : selected.map { L10n.t("reason.launch.yoloUnsupported", $0.name) } ?? ""
        return Toggle(isOn: Binding(get: { yoloOn }, set: { _ in toggleYolo() })) {
            VStack(alignment: .leading, spacing: 1) {
                Text(L10n.t("sheet.agentPick.yolo")).font(.body.weight(.medium)).foregroundStyle(theme.color(.text))
                Text(line.isEmpty ? " " : line).font(on ? .caption.monospaced() : .caption).foregroundStyle(theme.color(.secondary))
                    .lineLimit(1).truncationMode(.middle)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(theme.color(.text).opacity(0.05)))
        .disabled(!on)
        .opacity(shown ? 1 : 0)
        .accessibilityHidden(!shown)
        .accessibilityIdentifier("agentPick.yolo")
    }
}

/// One tile: the agent's mark (Shell: the terminal symbol) over its name;
/// selected: an accent wash and outline.
private struct TouchTile: View {
    let tile: AgentTile
    let selected: Bool
    let action: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: 18, style: .continuous)
        Button(action: action) {
            VStack(spacing: 6) {
                AgentMark(kind: tile.isShell ? nil : tile.id, size: 26, tint: .text)
                Text(tile.name).font(.caption).fontWeight(selected ? .semibold : .regular)
                    .foregroundStyle(theme.color(.text))
                    .lineLimit(2).multilineTextAlignment(.center).minimumScaleFactor(0.8)
            }
            .padding(.horizontal, 2)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, minHeight: 76)
            .background(shape.fill(selected ? theme.color(.link).opacity(0.14) : theme.color(.text).opacity(0.05)))
            .overlay(shape.strokeBorder(theme.color(.link), lineWidth: selected ? 2 : 0))
            .contentShape(shape)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(tile.name)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier("agentPick.tile.\(tile.id)")
    }
}
#endif
