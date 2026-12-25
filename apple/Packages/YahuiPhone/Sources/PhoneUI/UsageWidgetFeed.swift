#if os(iOS)
import AppState
import ChatHost
import Observation
import SwiftUI
import UsageWidget

/// The usage widget's file (`UsageSnapshotFile`): written each time the library's account usage projection or this
/// device's switches of what it shows change (a reading arrived), then WidgetKit is asked to reload. A projection that
/// knows no agent (before the first connection, after the client ended) writes nothing, so the widget keeps the last
/// reading and shows its age.
@MainActor final class UsageWidgetFeed {
    private var written: [UsageSnapshot.Provider]?
    private var watching = false
    /// The background refresh's wait (`writes()`): each snapshot written.
    private var listener: AsyncStream<UsageSnapshot>.Continuation?

    /// Once per process (every start of the client calls it).
    func watch(_ model: AppModel) {
        guard !watching else { return }
        watching = true
        observe(model)
    }

    private func observe(_ model: AppModel) {
        withObservationTracking { write(model) } onChange: {
            Task { @MainActor [weak self] in self?.observe(model) }
        }
    }

    /// The snapshots written from now on (the newest one kept until read); a later call ends the earlier stream.
    func writes() -> AsyncStream<UsageSnapshot> {
        listener?.finish()
        let (stream, continuation) = AsyncStream.makeStream(of: UsageSnapshot.self, bufferingPolicy: .bufferingNewest(1))
        listener = continuation
        return stream
    }

    private func write(_ model: AppModel) {
        let info = model.accountUsage.info
        let prefs = model.preferences
        let s = UsageSnapshot.make(info, shown: { prefs.showsUsage($0) }, hiddenGroups: prefs.hiddenUsageGroups, now: Date())
        guard !info.agents.isEmpty, s.providers != written, let url = UsageSnapshotFile.url else { return }
        do {
            try UsageSnapshotFile.write(s, to: url)
            written = s.providers
            UsageLimitsWidget.reload()
            listener?.yield(s)
        } catch {}
    }
}

/// Settings › Account Usage › Widget: which providers the Home Screen widget shows. The providers that have a reading,
/// each with its mark; a tap picks one (its place in the widget beside it) or takes it out; up to three, in the order
/// picked, or dragged into. With three picked the others dim and take no tap. Kept in the App Group's defaults, where
/// the widget reads it; nothing picked: the widget shows the first providers.
struct UsageWidgetSettingsSection: View {
    let model: AppModel
    @State private var choice = UsageWidgetChoice.load(UsageWidgetChoice.defaults)
    @Environment(\.theme) private var theme

    var body: some View {
        let prefs = model.preferences
        let providers = UsageSnapshot.make(model.accountUsage.info, shown: { prefs.showsUsage($0) }, hiddenGroups: prefs.hiddenUsageGroups,
                                           now: Date()).providers
        if !providers.isEmpty {
            let rows = choice.rows(providers)
            Section {
                ForEach(rows) { p in row(p) }
                    .onMove { from, to in change { $0.move(rows.map(\.kind), from: from, to: to) } }
            } header: { Text(L10n.t("usageWidget.settings")) }
        }
    }

    private func row(_ p: UsageSnapshot.Provider) -> some View {
        let place = choice.kinds.firstIndex(of: p.kind)
        return Button { change { $0.toggle(p.kind) } } label: {
            HStack(spacing: 12) {
                AgentMark(kind: p.kind, size: 22, tint: .text)
                Text(p.name).foregroundStyle(Color.primary)
                Spacer(minLength: 8)
                if let place {
                    Text(verbatim: "\(place + 1)")
                        .font(.footnote.weight(.semibold)).monospacedDigit()
                        .foregroundStyle(.white)
                        .frame(width: 22, height: 22)
                        .background(Circle().fill(theme.color(.nativeAccent)))
                }
            }
            .contentShape(Rectangle())
        }
        .disabled(place == nil && choice.full)
        .accessibilityIdentifier("settings.usageWidget.\(p.kind)")
        .accessibilityValue(place.map { "\($0 + 1)" } ?? "")
    }

    private func change(_ body: (inout UsageWidgetChoice) -> Void) {
        var c = choice
        body(&c)
        guard c != choice else { return }
        choice = c
        c.save(UsageWidgetChoice.defaults)
        UsageLimitsWidget.reload()
    }
}
#endif
