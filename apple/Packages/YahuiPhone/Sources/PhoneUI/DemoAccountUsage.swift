#if os(iOS) && DEBUG
import AppState
import Foundation

/// The demo fleet's account usage (DemoClient; the context popover's and the Info tab's UI tests, Settings ›
/// Account Usage): Claude Code read on studio (one account), Codex on studio (two accounts), Antigravity CLI on
/// build-box (one account, two quota groups), Grok Build read nowhere. Every window has its period. All made up. The
/// demo client is used as `any ClientAPI`, and `accountUsage()` is a requirement of that protocol, so this method,
/// not the protocol's default, is the one called.
extension DemoClient {
    func accountUsage() -> AccountUsageInfo { DemoAccountUsage.info }
}

enum DemoAccountUsage {
    /// The demo's clock: the first reading. The windows reset at fixed times after it, so their words are the same in
    /// every run at the same moment of it.
    static let start = Date()

    static let info: AccountUsageInfo = {
        let studio = "m-studio", build = "m-build"
        func at(_ s: TimeInterval) -> Date { DemoAccountUsage.start.addingTimeInterval(s) }
        func windows(_ five: Double, _ week: Double, group: String? = nil, name: String? = nil) -> [RateLimitWindowInfo] {
            [RateLimitWindowInfo(window: "five_hour", usedPercent: five, resetsAt: at(2 * 3600 + 10 * 60), observedAt: at(-60),
                                 group: group, groupName: name, period: 5 * 3600),
             RateLimitWindowInfo(window: "seven_day", usedPercent: week, resetsAt: at(3 * 86_400 + 4 * 3600), observedAt: at(-60),
                                 group: group, groupName: name, period: 7 * 86_400)]
        }
        func read(_ accounts: [UsageAccountInfo]) -> AgentUsageReadingInfo {
            AgentUsageReadingInfo(status: "ok", attemptedAt: at(-60), readAt: at(-60), accounts: accounts)
        }
        func assigned(_ kind: String, _ machine: String) -> UsageAssignmentInfo {
            UsageAssignmentInfo(agent: kind, machineId: machine, intervalS: 600)
        }
        let ready = UsageToolInfo(state: "ready", version: "4.25.0", latest: "4.25.0", checkedAt: at(-3600))
        return AccountUsageInfo(
            toolVersion: "4.25.0",
            agents: [
                AgentAccountUsageInfo(kind: "claude", name: "Claude Code", assignment: assigned("claude", studio),
                                      reading: read([UsageAccountInfo(label: "first@example.com", plan: "Max", windows: windows(40, 62))])),
                AgentAccountUsageInfo(kind: "codex", name: "Codex", assignment: assigned("codex", studio),
                                      reading: read([UsageAccountInfo(label: "second@example.com", plan: "Pro", windows: windows(12, 30)),
                                                     UsageAccountInfo(label: "third@example.com", plan: "Plus", windows: windows(8, 3))])),
                AgentAccountUsageInfo(kind: "agy", name: "Antigravity CLI", assignment: assigned("agy", build),
                                      reading: read([UsageAccountInfo(windows: windows(55, 20, group: "gemini-models", name: "Gemini Models")
                                                                      + windows(32, 10, group: "claude-and-gpt-models",
                                                                                name: "Claude and GPT models"))])),
                AgentAccountUsageInfo(kind: "grok", name: "Grok Build"),
            ],
            machines: [MachineUsageInfo(machineId: studio, reachable: true, tool: ready),
                       MachineUsageInfo(machineId: build, reachable: true, tool: ready)])
    }()
}
#endif
