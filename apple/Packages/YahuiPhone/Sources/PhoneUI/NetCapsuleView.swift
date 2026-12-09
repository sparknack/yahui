#if os(iOS)
import AppState
import DesignSystem
import SwiftUI
import UIKit

/// Settings › Network debug: a small glass capsule with the route in use, the live
/// rates down and up and the total; a tap opens the details (per hub and machine, the last route
/// change, Copy). Fixed-width digits: a new number never moves anything.
struct NetCapsuleView: View {
    let store: NetCapsuleStore
    /// A pane's machine (nil: Home, the hubs' routes).
    let machineId: String?
    let machines: [MachineInfo]
    /// Its own glass (not where something under it is the glass already: above the tab bar).
    var glass = true
    @State private var details = false
    @State private var flashOn = false
    @Environment(\.theme) private var theme

    var body: some View {
        let base = machineId.flatMap { store.route(machineId: $0) } ?? store.homeRoute ?? "Offline"
        let ms = machineId.flatMap { store.latency($0)?.last }
            ?? store.routes.keys.compactMap { store.latency($0)?.last }.max()
        let msText = ms.map { String(format: " · %.0f ms", $0) }
        let route = base + (msText ?? "")
        Button { details = true } label: {
            HStack(spacing: 6) {
                HStack(spacing: 0) {
                    Text(verbatim: base)
                    // The round trip in the sheet's latency colour (the number is always there too).
                    if let msText {
                        Text(verbatim: msText).foregroundStyle(NetLatencyStyle.color(NetLatencyTone.of(ms: ms), theme: theme))
                    }
                }
                .fontWeight(.semibold)
                Text("↓ \(NetCapsuleFormat.rate(store.rateDown))").frame(minWidth: 64, alignment: .leading)
                Text("↑ \(NetCapsuleFormat.rate(store.rateUp))").frame(minWidth: 60, alignment: .leading)
                Text("Σ \(NetCapsuleFormat.bytes(store.totalDown + store.totalUp))").frame(minWidth: 56, alignment: .leading)
            }
            .font(.system(size: 11).monospacedDigit())
            .lineLimit(1)
            .foregroundStyle(theme.color(.text))
            .padding(.horizontal, 10).padding(.vertical, 4)
            .background(Capsule().fill(theme.color(.attention).opacity(flashOn ? 0.35 : 0)))
            // Not `.interactive()` glass inside a button's label: it took the tap (the details did not open).
            .glassEffect(glass ? .regular : .identity, in: Capsule())
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("netCapsule")
        .accessibilityValue("\(route) down \(NetCapsuleFormat.rate(store.rateDown)) up \(NetCapsuleFormat.rate(store.rateUp)) total \(store.totalDown + store.totalUp)")
        .onChange(of: store.flash) { _, _ in
            withAnimation(.easeOut(duration: 0.15)) { flashOn = true }
            withAnimation(.easeIn(duration: 0.6).delay(0.6)) { flashOn = false }
        }
        // A sheet, not a popover: a popover from this overlay did not open on a tap in the Simulator.
        .sheet(isPresented: $details) {
            NetCapsuleDetails(store: store, machines: machines)
                .presentationDetents([.medium, .large])
        }
    }
}

/// The latency tones in the design system's status colours (green, amber, red; none: secondary grey).
enum NetLatencyStyle {
    static func color(_ tone: NetLatencyTone, theme: Theme) -> Color {
        switch tone {
        case .good: theme.color(.success)
        case .fair: theme.color(.attention)
        case .poor: theme.color(.danger)
        case .none: theme.color(.secondary)
        }
    }
}

/// The capsule's details: grouped sections with
/// a label and a right-aligned value per row (the value wraps under the label when it does not fit,
/// and always at the accessibility sizes). Relay and other addresses are host:port only.
struct NetCapsuleDetails: View {
    let store: NetCapsuleStore
    let machines: [MachineInfo]
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.theme) private var theme

    var body: some View {
        NavigationStack {
            List {
                Section("Route") {
                    NetDebugRow(label: "Now", value: store.homeRoute ?? "Offline")
                    ForEach(machines) { m in
                        NetDebugRow(label: m.label, value: store.route(machineId: m.id) ?? "Unreachable",
                                    detail: NetDebugFormat.hostPort(m.routeAddress))
                    }
                }
                Section {
                    NetDebugRow(label: "Rate ↓", value: NetCapsuleFormat.rate(store.rateDown))
                    NetDebugRow(label: "Rate ↑", value: NetCapsuleFormat.rate(store.rateUp))
                    NetDebugRow(label: "Total ↓", value: NetCapsuleFormat.bytes(store.totalDown))
                    NetDebugRow(label: "Total ↑", value: NetCapsuleFormat.bytes(store.totalUp))
                    if store.hubs.count > 1 {
                        ForEach(store.hubs) { h in
                            NetDebugRow(label: "Hub · " + h.name,
                                        value: "↓ " + NetCapsuleFormat.rate(h.rateDown) + "  ↑ " + NetCapsuleFormat.rate(h.rateUp),
                                        detail: "Total ↓ " + NetCapsuleFormat.bytes(h.totalDown) + "  ↑ " + NetCapsuleFormat.bytes(h.totalUp))
                        }
                    }
                } header: {
                    Text("Traffic")
                } footer: {
                    Text(verbatim: "Since " + store.since.formatted(date: .omitted, time: .shortened) + ". Bytes on the wire (TLS included).")
                }
                Section("Latency") {
                    ForEach(store.hubs) { h in
                        latencyRow("Hub · " + h.name, key: "hub:\(h.index)", stats: store.hubLatency(slot: h.index), fallback: h.lastMs)
                        if h.route == "relay" {
                            latencyRow("Relay leg · " + h.name, key: "relay:\(h.index)", stats: store.relayLeg(slot: h.index))
                        }
                    }
                    ForEach(machines) { m in
                        latencyRow(m.label, key: m.id, stats: store.latency(m.id),
                                   extra: store.beyondRelay(m.id).map { String(format: "beyond the relay ≈ %.0f ms (estimate)", $0) })
                    }
                    if store.hubs.isEmpty && machines.isEmpty { NetDebugRow(label: "No round trips yet", value: "—") }
                }
                Section("Links") {
                    if store.hubs.isEmpty { NetDebugRow(label: "No links", value: "—") }
                    ForEach(store.hubs) { h in
                        NetDebugRow(label: NetDebugFormat.linkKind(route: h.route, address: h.address),
                                    value: h.connected ? "Connected" : "Away",
                                    detail: linkDetail(h))
                            .accessibilityIdentifier("netCapsule.hub")
                    }
                }
                Section {
                    let events = NetDebugFormat.recentEvents(Array(store.lastChange.values))
                    if events.isEmpty { Text("No route changes").foregroundStyle(theme.color(.secondary)) }
                    ForEach(Array(events.enumerated()), id: \.offset) { _, c in eventRow(c) }
                } header: {
                    Text("Recent events")
                } footer: {
                    Text(verbatim: Self.footnote)
                }
            }
            .listStyle(.insetGrouped)
            .navigationTitle("Network debug")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button("Copy") { UIPasteboard.general.string = store.summary }
                        .accessibilityIdentifier("netCapsule.copy")
                }
            }
        }
    }

    static let footnote = "Round trips: one small request to each reachable machine every 5 s while this is on (about 720 messages an hour per machine; on a relay route they count as relayed messages). Bytes are on the wire (TLS included)."

    /// One latency row: the last round trip (coloured, with a dot), min / median / max under it.
    private func latencyRow(_ label: String, key: String, stats: NetLatencyStats?, fallback: Double? = nil, extra: String? = nil) -> some View {
        let cell = NetLatencyCell.make(ms: stats?.last ?? fallback, at: stats == nil ? nil : store.samples[key]?.last?.at)
        let spread = stats.map { String(format: "min %.0f · median %.0f · max %.0f ms", $0.min, $0.median, $0.max) }
        let detail = [spread, extra].compactMap { $0 }.joined(separator: " · ")
        return NetDebugRow(label: label, value: cell.text, detail: detail.isEmpty ? nil : detail, tone: cell.tone)
    }

    /// A link's address (host:port only) and, with more than one hub, its hub's name.
    private func linkDetail(_ h: NetCapsuleHub) -> String? {
        let parts = [NetDebugFormat.hostPort(h.address), store.hubs.count > 1 ? h.name : nil].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    private func eventRow(_ c: NetRouteChange) -> some View {
        let layout = typeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 2))
            : AnyLayout(HStackLayout(alignment: .firstTextBaseline, spacing: 10))
        return layout {
            Text(verbatim: c.at.formatted(date: .omitted, time: .standard))
                .monospacedDigit()
                .foregroundStyle(theme.color(.secondary))
            Text(verbatim: NetDebugFormat.eventText(c))
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.subheadline)
        .accessibilityElement(children: .combine)
    }
}

/// A label and a right-aligned value (monospaced digits); the value goes under the label when the two
/// do not fit on a line, and always at the accessibility sizes. An optional detail line under both.
struct NetDebugRow: View {
    let label: String
    let value: String
    var detail: String? = nil
    /// A latency value: coloured, with a dot (the text always says the value, "—" or "timeout").
    var tone: NetLatencyTone? = nil
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            if typeSize.isAccessibilitySize {
                stacked
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(alignment: .firstTextBaseline, spacing: 0) {
                        Text(verbatim: label)
                        Spacer(minLength: 12)
                        valueView
                    }
                    stacked
                }
            }
            if let detail {
                Text(verbatim: detail)
                    .font(.footnote)
                    .monospacedDigit()
                    .foregroundStyle(theme.color(.secondary))
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var stacked: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: label)
            valueView
        }
    }

    private var valueView: some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            if let tone, tone != .none {
                Circle()
                    .fill(NetLatencyStyle.color(tone, theme: theme))
                    .frame(width: 8, height: 8)
                    .alignmentGuide(.firstTextBaseline) { $0[.bottom] }
                    .accessibilityHidden(true)
            }
            Text(verbatim: value)
                .monospacedDigit()
                .foregroundStyle(tone.map { NetLatencyStyle.color($0, theme: theme) } ?? theme.color(.secondary))
        }
    }
}
#endif
