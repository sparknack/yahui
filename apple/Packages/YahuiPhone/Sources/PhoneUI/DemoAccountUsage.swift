#if os(iOS) && DEBUG
import AppState
import Foundation

/// The demo fleet's account usage (DemoClient; the context popover's and the Info tab's UI tests, Settings ›
/// Account Usage): Claude Code read on studio (one account), Codex on studio (two accounts), Antigravity CLI on
/// build-box (one account, two quota groups), Grok Build read nowhere. Every window has its period. All made up. The
/// demo client is used as `any ClientAPI`, and `accountUsage()` is a requirement of that protocol, so this method,
/// not the protocol's default, is the one called. The readings were taken a minute before the client was made, so a
/// client made later (the usage widget's background refresh after the client ended) brings a newer reading. With
/// `YAHUI_UITEST_DEMO_USAGE` (a comma-separated list of agent kinds, or `none`; the sidebar foot's pictures) only those
/// agents have a reading; with `YAHUI_UITEST_DEMO_USAGE_HOT` Claude Code and Codex's first account have used 86 % of their 5-hour windows.
extension DemoClient {
    func accountUsage() -> AccountUsageInfo { DemoAccountUsage.info(readAt: made.addingTimeInterval(-60)) }
}

enum DemoAccountUsage {
    static let readKinds: Set<String>? = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_USAGE"].map { Set($0.split(separator: ",").map(String.init)) }
    static let hot = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_USAGE_HOT"] != nil

    /// The demo's clock: the first reading. The windows reset at fixed times after it, so their words are the same in
    /// every run at the same moment of it.
    static let start = Date()

    static func info(readAt: Date) -> AccountUsageInfo {
        let studio = "m-studio", build = "m-build"
        func at(_ s: TimeInterval) -> Date { DemoAccountUsage.start.addingTimeInterval(s) }
        func windows(_ five: Double, _ week: Double, group: String? = nil, name: String? = nil) -> [RateLimitWindowInfo] {
            [RateLimitWindowInfo(window: "five_hour", usedPercent: five, resetsAt: at(2 * 3600 + 10 * 60), observedAt: at(-60),
                                 group: group, groupName: name, period: 5 * 3600),
             RateLimitWindowInfo(window: "seven_day", usedPercent: week, resetsAt: at(3 * 86_400 + 4 * 3600), observedAt: at(-60),
                                 group: group, groupName: name, period: 7 * 86_400)]
        }
        func read(_ accounts: [UsageAccountInfo]) -> AgentUsageReadingInfo {
            AgentUsageReadingInfo(status: "ok", attemptedAt: readAt, readAt: readAt, accounts: accounts)
        }
        func assigned(_ kind: String, _ machine: String) -> UsageAssignmentInfo {
            UsageAssignmentInfo(agent: kind, machineId: machine, intervalS: 600)
        }
        let ready = UsageToolInfo(state: "ready", version: "4.25.0", latest: "4.25.0", checkedAt: at(-3600))
        return AccountUsageInfo(
            toolVersion: "4.25.0",
            agents: [
                AgentAccountUsageInfo(kind: "claude", name: "Claude Code", assignment: assigned("claude", studio),
                                      reading: read([UsageAccountInfo(label: "first@example.com", plan: "Max", windows: windows(hot ? 86 : 40, 62))])),
                AgentAccountUsageInfo(kind: "codex", name: "Codex", assignment: assigned("codex", studio),
                                      reading: read([UsageAccountInfo(label: "second@example.com", plan: "Pro", windows: windows(hot ? 86 : 12, 30)),
                                                     UsageAccountInfo(label: "third@example.com", plan: "Plus", windows: windows(8, 3))])),
                AgentAccountUsageInfo(kind: "agy", name: "Antigravity CLI", assignment: assigned("agy", build),
                                      reading: read([UsageAccountInfo(windows: windows(55, 20, group: "gemini-models", name: "Gemini Models")
                                                                      + windows(32, 10, group: "claude-and-gpt-models",
                                                                                name: "Claude and GPT models"))])),
                AgentAccountUsageInfo(kind: "grok", name: "Grok Build"),
            ].map { a in readKinds.map { $0.contains(a.kind) } ?? true ? a : AgentAccountUsageInfo(kind: a.kind, name: a.name) },
            machines: [MachineUsageInfo(machineId: studio, reachable: true, tool: ready),
                       MachineUsageInfo(machineId: build, reachable: true, tool: ready)])
    }
}
#endif
