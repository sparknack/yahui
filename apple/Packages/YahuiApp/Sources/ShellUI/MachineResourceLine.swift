import AppState
import DesignSystem
import PaneLayout
import SwiftUI

private struct MachineResourcePollingKey: EnvironmentKey {
    static let defaultValue = true
}
extension EnvironmentValues {
    var machineResourcePolling: Bool {
        get { self[MachineResourcePollingKey.self] }
        set { self[MachineResourcePollingKey.self] = newValue }
    }
}

/// CPU history + percentage, physical RAM meter + percentage. The compact
/// alternative keeps numbers when a split window makes the sidebar narrow.
struct MachineResourceLine: View {
    let model: AppModel
    let machineId: String
    @State private var readings = MachineResourcesModel()
    @Environment(\.machineResourcePolling) private var pollingEnabled
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.theme) private var theme

    private struct TaskKey: Hashable {
        let machine: String
        let online: Bool
        let active: Bool
        let client: ObjectIdentifier?
    }
    private var online: Bool { model.connection.machine(machineId)?.reachable == true }
    private var active: Bool { scenePhase == .active && pollingEnabled }
    private var taskKey: TaskKey {
        TaskKey(machine: machineId, online: online, active: active, client: model.client.map { ObjectIdentifier($0) })
    }
    private var message: String? {
        if !online { return L10n.t("resources.offline") }
        if !active { return L10n.t("resources.paused") }
        switch readings.status {
        case .live: return nil
        case .waiting: return L10n.t("resources.waiting")
        case .unavailable: return L10n.t("resources.unavailable")
        case .stale: return L10n.t("resources.stale")
        }
    }
    var body: some View {
        Group {
            if let message {
                Text(message).foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1)
            } else if let sample = readings.sample {
                MachineResourceGauges(sample: sample, history: readings.history)
                .help(sample.details)
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(sample.details)
            }
        }
        .font(.yahui(.macCaption))
        .monospacedDigit()
        .task(id: taskKey) {
            readings.reset()
            guard online, active, let client = model.client else { return }
            await readings.run(client: client, machineId: machineId)
        }
        .debugFrame("machine-resources:\(machineId)")
    }

}

/// Pure presentation, also rendered with constructed samples in the view tests.
struct MachineResourceGauges: View {
    let sample: MachineResourceSample
    let history: [Double]
    @Environment(\.theme) private var theme

    var body: some View {
        ViewThatFits(in: .horizontal) {
            line(sample, graphs: true)
            line(sample, graphs: false)
        }
        .font(.yahui(.macCaption))
        .monospacedDigit()
    }

    private func color(_ value: Double?, warning: Double) -> Color {
        guard let value else { return theme.color(.nativeSecondary) }
        return theme.color(value >= 90 ? .danger : value >= warning ? .attention : .nativeSecondary)
    }
    private func percent(_ value: Double?, warning: Double) -> some View {
        Text(value.map { String(format: "%.0f%%", $0) } ?? "—")
            .frame(width: 31, alignment: .trailing)
            .foregroundStyle(color(value, warning: warning))
    }
    private func line(_ sample: MachineResourceSample, graphs: Bool) -> some View {
        HStack(spacing: 5) {
            Text("CPU").foregroundStyle(theme.color(.nativeSecondary))
            if graphs {
                HStack(alignment: .bottom, spacing: 1) {
                    ForEach(0..<16, id: \.self) { i in
                        let index = i - (16 - history.count)
                        let value: Double? = index >= 0 ? history[index] : nil
                        RoundedRectangle(cornerRadius: 0.5)
                            .fill(color(value, warning: 75).opacity(value == nil ? 0.25 : 1))
                            .frame(width: 2, height: max(1, (value ?? 0) * 0.11))
                    }
                }.frame(width: 47, height: 11, alignment: .bottom).accessibilityHidden(true)
            }
            percent(sample.cpu, warning: 75)
            Text("MEM").foregroundStyle(theme.color(.nativeSecondary)).padding(.leading, 3)
            if graphs {
                ZStack(alignment: .leading) {
                    Capsule().fill(theme.color(.nativeSecondary).opacity(0.2))
                    Capsule().fill(color(sample.memoryPercent, warning: 80))
                        .frame(width: 28 * (sample.memoryPercent ?? 0) / 100)
                }.frame(width: 28, height: 5).accessibilityHidden(true)
            }
            percent(sample.memoryPercent, warning: 80)
        }.fixedSize(horizontal: true, vertical: false)
    }
}
