import AppState
import DesignSystem
import PaneLayout
import SwiftUI

// Network Debug (docs/02-gateway/02.04): a plain, dense view of the core's
// application-byte counters, per machine and per link, with each link's
// per-purpose breakdown. The Mac shows it in its own window (Window ›
// Network Debug…, ⌥⇧⌘N, or the status popover); the iPad as a sheet from
// the status popover. The state is `NetworkDebugModel` (AppState): the view
// opens its feed when it appears and closes it when it disappears, so
// nothing is polled while it is not shown.

/// Opens Network Debug where the window cannot (iPad: the shell sets it to
/// present the sheet). The Mac opens its window by id.
public struct ShowNetworkDebug: Sendable {
    let action: @MainActor @Sendable () -> Void
    public init(_ action: @escaping @MainActor @Sendable () -> Void) { self.action = action }
    @MainActor public func callAsFunction() { action() }
}

extension EnvironmentValues {
    @Entry public var showNetworkDebug: ShowNetworkDebug? = nil
}

public struct NetworkDebugView: View {
    /// The Mac window's scene id.
    public static let windowId = "network-debug"

    let app: AppModel
    @State private var model = NetworkDebugModel()
    @State private var collapsed: Set<String> = []
    @State private var showCoverage = false
    @Environment(\.theme) private var theme

    public init(app: AppModel) { self.app = app }

    public var body: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Layout.macDebugHeaderSpacing) {
            header
            coverage
            Divider()
            if model.sections.isEmpty {
                ContentUnavailableView(statusText, systemImage: "network")
                    .frame(maxWidth: .infinity, minHeight: DesignTokens.Layout.macDebugEmptyMinHeight)
            } else {
                ScrollView([.vertical, .horizontal]) {
                    VStack(alignment: .leading, spacing: DesignTokens.Layout.macDebugSectionSpacing) {
                        ForEach(model.sections) { s in section(s) }
                    }
                    .padding(.vertical, DesignTokens.Layout.macDebugHeaderSpacing)
                }
            }
        }
        .padding(DesignTokens.Layout.macDebugPadding)
        .onAppear { NetworkDebugModel.shown = model; model.start(source: app.client as? NetworkDebugSource) }
        .onDisappear { model.stop(); if NetworkDebugModel.shown === model { NetworkDebugModel.shown = nil } }
        // A new client (reconnected app, another invite): a new feed.
        .onChange(of: app.client.map { ObjectIdentifier($0) }) { _, _ in
            if !model.paused { model.start(source: app.client as? NetworkDebugSource) }
        }
        .debugFrame("network-debug")
    }

    // MARK: Header

    private var statusText: String {
        switch model.status {
        case .idle, .waiting: NetStrings.t("network.status.waiting")
        case .live: NetStrings.t("network.status.live", model.updatedAt.map { $0.formatted(date: .omitted, time: .standard) } ?? "")
        case .paused: NetStrings.t("network.status.paused")
        case .unavailable: NetStrings.t("network.status.unavailable")
        case .failed(let m): m
        }
    }

    private var statusColor: ColorToken {
        switch model.status {
        case .live: .success
        case .paused, .waiting, .idle: .nativeTertiary
        case .unavailable, .failed: .danger
        }
    }

    private var header: some View {
        HStack(spacing: DesignTokens.Layout.macDebugStatusSpacing) {
            Circle().fill(theme.color(statusColor))
                .frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
            Text(statusText).font(.yahui(.macBody)).lineLimit(1)
            Spacer(minLength: DesignTokens.Layout.macDebugSectionSpacing)
            Toggle(NetStrings.t("network.hideOwn"), isOn: $model.hideOwnTraffic)
                .font(.yahui(.macBody))
                .debugFrame("network-debug-hide-own")
            Button(NetStrings.t(model.paused ? "network.resume" : "network.pause")) {
                model.setPaused(!model.paused)
            }
            .debugFrame("network-debug-pause")
            Button(NetStrings.t("network.reset")) { Task { await model.reset() } }
                .disabled(model.resetting || model.paused || model.status == .unavailable)
                .debugFrame("network-debug-reset")
            Button(NetStrings.t("network.copy")) { Platform.copy(model.copyText()) }
                .disabled(model.sections.isEmpty)
                .debugFrame("network-debug-copy")
        }
    }

    private var coverage: some View {
        VStack(alignment: .leading, spacing: DesignTokens.Layout.macDebugHeaderSpacing) {
            Text(model.coverage?.note ?? NetStrings.t("network.coverage.short"))
                .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
            if let c = model.coverage {
                DisclosureGroup(NetStrings.t("network.coverage.details"), isExpanded: $showCoverage) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(NetStrings.t("network.coverage.measured")).bold()
                        ForEach(c.measured, id: \.self) { Text("• \($0)") }
                        Text(NetStrings.t("network.coverage.excluded")).bold().padding(.top, 4)
                        ForEach(c.excluded, id: \.self) { Text("• \($0)") }
                    }
                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    .textSelection(.enabled)
                }
                .font(.yahui(.macCaption))
            }
        }
    }

    // MARK: Sections

    private func healthColor(_ h: NetSection.Health) -> ColorToken {
        switch h {
        case .ok: .success
        case .warning: .attention
        case .down: .danger
        }
    }

    private func section(_ s: NetSection) -> some View {
        VStack(alignment: .leading, spacing: DesignTokens.Layout.macDebugTableRowSpacing) {
            HStack(spacing: DesignTokens.Layout.macDebugStatusSpacing) {
                Circle().fill(theme.color(healthColor(s.health)))
                    .frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
                Text(s.title).font(.yahui(.macHeadline))
                Text(s.subtitle).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
            }
            if let note = s.note {
                Text(note).font(.yahui(.macCaption)).foregroundStyle(theme.color(.attention)).textSelection(.enabled)
            }
            Grid(alignment: .trailing, horizontalSpacing: DesignTokens.Layout.macDebugTableColumnSpacing / 2,
                 verticalSpacing: DesignTokens.Layout.macDebugTableRowSpacing) {
                headerRow
                ForEach(s.links) { l in
                    linkRow(l)
                    if !collapsed.contains(l.id) {
                        ForEach(l.purposes) { p in purposeRow(p, local: !l.network) }
                    }
                }
            }
            .font(.yahui(.macCaption))
            .monospacedDigit()
        }
        .debugFrame("network-debug-section:\(s.id)")
    }

    // Grid cells carry their own style (a modifier on a GridRow is not
    // relied on to reach its cells).

    private static let columns = ["↓ 1 s", "↑ 1 s", "↓ 10 s", "↑ 10 s", "↓ 60 s", "↑ 60 s"]

    private var headerRow: some View {
        GridRow {
            Text(NetStrings.t("network.col.link")).bold()
                .foregroundStyle(theme.color(.nativeSecondary))
                .gridColumnAlignment(.leading)
            ForEach(Self.columns + [NetStrings.t("network.col.totalIn"), NetStrings.t("network.col.totalOut"),
                                    NetStrings.t("network.col.messages"), NetStrings.t("network.col.requests"),
                                    "avg", "p50", "p95"], id: \.self) { h in
                Text(h).bold().foregroundStyle(theme.color(.nativeSecondary))
            }
        }
    }

    private func linkRow(_ l: NetLinkRow) -> some View {
        let color = theme.color(l.network ? .nativeText : .nativeSecondary)
        return GridRow {
            Button {
                if collapsed.contains(l.id) { collapsed.remove(l.id) } else { collapsed.insert(l.id) }
            } label: {
                HStack(alignment: .firstTextBaseline, spacing: 4) {
                    Image(systemName: collapsed.contains(l.id) ? "chevron.right" : "chevron.down")
                        .foregroundStyle(theme.color(.nativeTertiary))
                    VStack(alignment: .leading, spacing: 0) {
                        Text(l.title).bold().foregroundStyle(color)
                        Text(l.detail).foregroundStyle(theme.color(.nativeSecondary))
                    }
                }
            }
            .buttonStyle(.plain)
            .gridColumnAlignment(.leading)
            .debugFrame("network-debug-link:\(l.id)")
            ForEach(Array(Self.values(l.figures).enumerated()), id: \.offset) { _, v in
                Text(v).foregroundStyle(color)
            }
        }
    }

    private func purposeRow(_ p: NetPurposeRow, local: Bool) -> some View {
        let color = theme.color(local ? .nativeTertiary : .nativeSecondary)
        return GridRow {
            Text(p.title).foregroundStyle(color).padding(.leading, 22).gridColumnAlignment(.leading)
            ForEach(Array(Self.values(p.figures).enumerated()), id: \.offset) { _, v in
                Text(v).foregroundStyle(color)
            }
        }
    }

    /// The figures in column order.
    private static func values(_ f: NetFigures) -> [String] {
        var v: [String] = []
        for i in 0..<3 { v.append(NetFormat.rate(f.rateIn[i])); v.append(NetFormat.rate(f.rateOut[i])) }
        v.append(NetFormat.bytes(f.totalIn.bytes))
        v.append(NetFormat.bytes(f.totalOut.bytes))
        v.append("\(f.totalIn.messages)/\(f.totalOut.messages)")
        v.append(f.requests == 0 ? "–" : (f.errors > 0 ? "\(f.requests) (\(f.errors)✕)" : "\(f.requests)"))
        v.append(NetFormat.ms(f.avgMs))
        v.append(NetFormat.ms(f.p50Ms))
        v.append(NetFormat.ms(f.p95Ms))
        return v
    }
}

/// The status popover's entry (Mac: opens the window; iPad: the sheet the
/// shell provides through `showNetworkDebug`).
struct NetworkDebugButton: View {
    let model: AppModel
    let close: () -> Void
    @Environment(\.theme) private var theme
    @Environment(\.showNetworkDebug) private var show
    #if os(macOS)
    @Environment(\.openWindow) private var openWindow
    #endif

    var body: some View {
        // Hidden until Settings' version number was clicked five times (DebugSwitches).
        #if os(macOS)
        let available = model.debug.unlocked
        #else
        let available = show != nil && model.debug.unlocked
        #endif
        if available {
            Button {
                close()
                #if os(macOS)
                openWindow(id: NetworkDebugView.windowId)
                #else
                show?()
                #endif
            } label: {
                HStack {
                    Text(L10n.t("connection.networkDebug"))
                    Spacer()
                    if let k = model.shortcuts.chord(.networkDebug) {
                        Text(k.display).foregroundStyle(theme.color(.nativeSecondary))
                    }
                }
            }
            .buttonStyle(.plain)
            .debugFrame("popover-network-debug")
        }
    }
}
