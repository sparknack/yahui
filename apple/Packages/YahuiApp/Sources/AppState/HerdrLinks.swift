import Foundation
import Observation

// Herdr addresses in chat messages (docs/01-overview/01.03-product-features.md, links in messages): the native chat
// draws one as a link only while a pane has it (`HerdrAddressIndex`, kept by `CatalogStore`); the chat page finds
// them by their shape. A click posts the address as written; here it is matched against the machines and the
// catalogs this client already holds (no request to the hub or to Herdr), and the window jumps to the one pane
// it names, after a confirmation unless the user chose "Don't ask again" on this device.

/// What a written Herdr address names among the panes this client knows.
public enum HerdrAddressMatch: Equatable, Sendable {
    case pane(PaneLocation)
    /// Not an address, or no pane has it.
    case none
    /// More than one pane has it (two machines with the same name, say).
    case several
}

/// One machine as Herdr addresses name it: Copy Herdr Address writes `herdrName`, else `label`.
public struct HerdrAddressMachine: Equatable, Sendable {
    public var id: String
    public var label: String
    public var herdrName: String?

    public init(id: String, label: String, herdrName: String?) {
        self.id = id; self.label = label; self.herdrName = herdrName
    }
}

public enum HerdrAddressRules {
    /// The parts of `text` (`machine:workspace:tab:pane`, `workspace:tab:pane` or `tab:pane`): two to four,
    /// none empty; nil for anything else.
    public static func parts(_ text: String) -> [String]? {
        let p = text.trimmingCharacters(in: .whitespaces).split(separator: ":", omittingEmptySubsequences: false).map(String.init)
        guard (2...4).contains(p.count), !p.contains(where: \.isEmpty) else { return nil }
        return p
    }

    /// A pane's whole address from the machine's name and the catalog's part after it (`PaneInfo.herdrAddress`):
    /// Herdr's `w1:t2:p3` (always with `:`) after `machine:`, herdr-core's terminal ID `t2w` (never a `:`) after
    /// `machine/`.
    public static func paneAddress(machine: String, local: String) -> String {
        local.contains(":") ? "\(machine):\(local)" : "\(machine)/\(local)"
    }

    /// The pane `text` names. A machine left out is `machineId`'s, a workspace left out `workspaceId`'s (the
    /// pane the message is shown in). A written machine matches the name Copy Herdr Address writes (Herdr's
    /// name, else Yahui's label) or the label, letter case aside. Exactly one pane must match.
    /// (`HerdrAddressIndex.match` on an index built for this one question.)
    public static func resolve(_ text: String, machineId: String, workspaceId: String?, machines: [HerdrAddressMachine],
                               catalogs: [CatalogSnapshot]) -> HerdrAddressMatch {
        HerdrAddressIndex(machines: machines, catalogs: catalogs).match(text, machineId: machineId, workspaceId: workspaceId)
    }
}

/// Every pane address the client can name, from the machines and catalogs it holds: Herdr's
/// `machine:workspace:tab:pane` (the machine by Herdr's name or Yahui's label, letter case aside),
/// `workspace:tab:pane` on a given machine and `tab:pane` in a given workspace; herdr-core's `machine/terminal`
/// and the bare terminal ID on a given machine. Each written form is one or two dictionary lookups (two machines
/// with one name: one per machine). A stale catalog keeps its addresses; a machine whose catalog is gone has none.
///
/// `generation` changes exactly when the set of addresses changes (a pane with an address opens or closes, a
/// machine comes, goes or is renamed), not with any other change of a catalog: what was decided about a written
/// address stays right while it is the same.
public struct HerdrAddressIndex: Sendable {
    public private(set) var generation = 0
    private var machines: [HerdrAddressMachine] = []
    /// A machine's names, lower-cased → the machines with that name.
    private var named: [String: [String]] = [:]
    private var byMachine: [String: Addresses] = [:]

    /// One machine's pane addresses, from its catalog's panes.
    struct Addresses: Sendable {
        /// Herdr's `w1:t2:p3`.
        var herdr: [String: [PaneLocation]] = [:]
        /// Herdr's `t2:p3`, by workspace (`<workspace id>` NUL `t2:p3`).
        var tabPane: [String: [PaneLocation]] = [:]
        /// herdr-core's terminal ID (`t2w`).
        var core: [String: [PaneLocation]] = [:]
        /// What these were made from: the same panes again change nothing.
        var panes: [PaneInfo] = []

        init(machineId: String, panes: [PaneInfo]) {
            self.panes = panes
            for p in panes {
                guard let a = p.herdrAddress, !a.isEmpty else { continue }
                let at = PaneLocation(machineId: machineId, workspaceId: p.workspaceId, tabId: p.tabId, paneId: p.id)
                if let parts = HerdrAddressRules.parts(a) {
                    guard parts.count == 3 else { continue }
                    herdr[a, default: []].append(at)
                    tabPane[p.workspaceId + "\u{0}" + parts[1] + ":" + parts[2], default: []].append(at)
                } else if !a.contains(":"), !a.contains("/") {
                    core[a, default: []].append(at)
                }
            }
        }

        func sameAddresses(as other: Addresses) -> Bool {
            func same(_ a: [String: [PaneLocation]], _ b: [String: [PaneLocation]]) -> Bool {
                a.count == b.count && a.keys.allSatisfy { b[$0] != nil }
            }
            return same(herdr, other.herdr) && same(tabPane, other.tabPane) && same(core, other.core)
        }

        var isEmpty: Bool { herdr.isEmpty && core.isEmpty }
    }

    public init() {}

    /// Built whole (catalogs of one machine given twice are taken together).
    public init(machines: [HerdrAddressMachine], catalogs: [CatalogSnapshot]) {
        var panes: [String: [PaneInfo]] = [:]
        for c in catalogs { panes[c.machineId, default: []].append(contentsOf: c.panes) }
        for (m, p) in panes { byMachine[m] = Addresses(machineId: m, panes: p) }
        setMachines(machines)
        generation = 0
    }

    /// The machines as addresses name them changed (or not).
    public mutating func setMachines(_ machines: [HerdrAddressMachine]) {
        guard machines != self.machines else { return }
        self.machines = machines
        var named: [String: [String]] = [:]
        for m in machines {
            for name in Set([m.herdrName, m.label].compactMap { $0?.lowercased() }) where !name.isEmpty {
                named[name, default: []].append(m.id)
            }
        }
        if named != self.named {
            self.named = named
            generation &+= 1
        }
    }

    /// Machine `machineId`'s catalog changed (nil: it is no longer known).
    public mutating func setCatalog(_ machineId: String, _ catalog: CatalogSnapshot?) {
        guard let catalog else {
            if let old = byMachine.removeValue(forKey: machineId), !old.isEmpty { generation &+= 1 }
            return
        }
        if let old = byMachine[machineId], old.panes == catalog.panes { return }
        let new = Addresses(machineId: machineId, panes: catalog.panes)
        let same = byMachine[machineId].map { $0.sameAddresses(as: new) } ?? new.isEmpty
        byMachine[machineId] = new
        if !same { generation &+= 1 }
    }

    /// The pane `text` names, read from the pane of `machineId` (and `workspaceId`) a message is shown in.
    public func match(_ text: String, machineId: String, workspaceId: String?) -> HerdrAddressMatch {
        let found = panes(text, machineId: machineId, workspaceId: workspaceId)
        switch found.count {
        case 1: return .pane(found[0])
        case 0: return .none
        default: return .several
        }
    }

    /// Whether a pane has the address `text` (one or several), from where `match` reads it.
    public func names(_ text: String, machineId: String, workspaceId: String?) -> Bool {
        !panes(text, machineId: machineId, workspaceId: workspaceId).isEmpty
    }

    private func panes(_ raw: String, machineId: String, workspaceId: String?) -> [PaneLocation] {
        let text = raw.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty else { return [] }
        func onMachines(_ name: Substring, _ pick: (Addresses) -> [PaneLocation]?) -> [PaneLocation] {
            let ids = named[name.lowercased()] ?? []
            if ids.count == 1 { return byMachine[ids[0]].flatMap(pick) ?? [] }
            return ids.flatMap { byMachine[$0].flatMap(pick) ?? [] }
        }
        // herdr-core: `machine/t2w`, or the bare ID on the message's machine.
        if !text.contains(":") {
            let p = text.split(separator: "/", omittingEmptySubsequences: false)
            switch p.count {
            case 1: return byMachine[machineId]?.core[text] ?? []
            case 2 where !p[0].isEmpty && !p[1].isEmpty: return onMachines(p[0]) { $0.core[String(p[1])] }
            default: return []
            }
        }
        guard !text.contains("/"), let p = HerdrAddressRules.parts(text) else { return [] }
        switch p.count {
        case 4: return onMachines(Substring(p[0])) { $0.herdr[p[1] + ":" + p[2] + ":" + p[3]] }
        case 3: return byMachine[machineId]?.herdr[text] ?? []
        default:
            // `tab:pane`: in the message's own workspace.
            guard let workspaceId else { return [] }
            return byMachine[machineId]?.tabPane[workspaceId + "\u{0}" + text] ?? []
        }
    }
}

/// The jump confirmation (`AppModel.openHerdrAddress`): where to, from where.
public struct HerdrJumpAsk: Equatable, Sendable, Identifiable {
    public let id = UUID()
    /// As the message wrote it.
    public var address: String
    public var target: PaneLocation
    /// The pane of the message's page (where the user was), when known.
    public var from: PaneLocation?
    /// The target in words: machine › workspace › tab › pane.
    public var targetName: String
    /// After the jump the platform offers the way back (the iPhone's Pane menu): the question says so.
    public var offersReturn: Bool

    public init(address: String, target: PaneLocation, from: PaneLocation?, targetName: String, offersReturn: Bool = false) {
        self.address = address; self.target = target; self.from = from; self.targetName = targetName; self.offersReturn = offersReturn
    }

    /// What the question says under its title: the target, and the way back where there is one.
    public var message: String {
        offersReturn ? targetName + "\n\n" + L10n.t("herdrLink.returnNote") : targetName
    }
}

/// "Don't ask again" of the jump confirmation, kept on this device; Settings › Chat turns the question back on.
@MainActor @Observable public final class HerdrLinkPreference {
    /// A click on a Herdr address jumps without asking.
    public private(set) var jumpsWithoutAsking: Bool
    @ObservationIgnored private let storage: PreferenceStorage

    public init(storage: PreferenceStorage) {
        self.storage = storage
        jumpsWithoutAsking = storage.load(Bool.self, forKey: PreferenceKey.herdrJumpWithoutAsking) ?? false
    }

    public func setJumpsWithoutAsking(_ on: Bool) {
        guard on != jumpsWithoutAsking else { return }
        jumpsWithoutAsking = on
        storage.save(on, forKey: PreferenceKey.herdrJumpWithoutAsking)
    }

    /// Settings' "Ask before jumping to a pane": the same preference, said the positive way.
    public var asksBeforeJumping: Bool {
        get { !jumpsWithoutAsking }
        set { setJumpsWithoutAsking(!newValue) }
    }
}

extension MachineInfo {
    /// The machine's name in a Herdr address (`AppModel.herdrAddress`): Herdr's own name of it, else Yahui's label.
    var herdrAddressName: String { herdrName ?? label }
}

extension AppModel {
    /// The workspace a `tab:pane` address written in a message of the pane `paneId` is in: the pane's, else the
    /// window's when it is on that machine.
    public func herdrAddressWorkspace(machineId: String, paneId: String) -> String? {
        catalog.catalog(machineId)?.pane(paneId)?.workspaceId
            ?? window.selectedWorkspace.flatMap { $0.machineId == machineId ? $0.workspaceId : nil }
    }

    /// What `address` (as a message wrote it) names, from the pane `paneId` of `machineId` the message is shown in.
    public func resolveHerdrAddress(_ address: String, machineId: String, paneId: String) -> HerdrAddressMatch {
        catalog.herdrAddresses.match(address, machineId: machineId, workspaceId: herdrAddressWorkspace(machineId: machineId, paneId: paneId))
    }

    /// A Herdr address clicked in a chat message of the pane `paneId`: the one pane it names, after the
    /// confirmation (`dialogs.herdrJump`) unless the user chose not to be asked; no unique pane: one sentence
    /// in a toast, and nothing moves.
    public func openHerdrAddress(_ address: String, machineId: String, paneId: String) {
        switch resolveHerdrAddress(address, machineId: machineId, paneId: paneId) {
        case .none:
            commands.toasts.show(.info, L10n.t("herdrLink.noPane", address), key: "herdr:link")
        case .several:
            commands.toasts.show(.info, L10n.t("herdrLink.severalPanes", address), key: "herdr:link")
        case .pane(let target):
            let from = catalog.catalog(machineId)?.pane(paneId).map {
                PaneLocation(machineId: machineId, workspaceId: $0.workspaceId, tabId: $0.tabId, paneId: paneId)
            } ?? currentLocation
            if herdrLinks.jumpsWithoutAsking {
                jump(to: target, from: from)
            } else {
                dialogs.herdrJump = HerdrJumpAsk(address: address, target: target, from: from, targetName: herdrTargetName(target),
                                                 offersReturn: from != nil && jumpOffersReturn())
            }
        }
    }

    /// Jump (and, with `dontAskAgain`, never ask on this device again).
    public func confirmHerdrJump(dontAskAgain: Bool = false) {
        guard let ask = dialogs.herdrJump else { return }
        dialogs.herdrJump = nil
        dialogs.closed(.succeeded)
        if dontAskAgain { herdrLinks.setJumpsWithoutAsking(true) }
        jump(to: ask.target, from: ask.from)
    }

    public func cancelHerdrJump() {
        guard dialogs.herdrJump != nil else { return }
        dialogs.herdrJump = nil
        dialogs.closed(.cancelled)
    }

    /// The window shows `target`: the platform's own way (`paneJump`: the iPhone's screens), else this window's
    /// selection (workspace, tab, focused pane), which Back then leads away from.
    func jump(to target: PaneLocation, from: PaneLocation?) {
        if let paneJump, paneJump(target, from) { return }
        select(workspace: WorkspaceRef(machineId: target.machineId, workspaceId: target.workspaceId))
        window.selectTab(target.tabId, in: target.workspaceId)
        window.focusPane(target.paneId, in: target.tabId)
        focusArea = .panes
    }

    /// An agent's pane: its terminal's first pane, on `machineId`, or (nil: a row of several machines) on the machine
    /// whose catalog has the terminal.
    public func agentPane(terminalId: String, machineId: String?) -> PaneLocation? {
        for m in machineId.map({ [$0] }) ?? catalog.catalogs.keys.sorted() {
            guard let c = catalog.catalog(m), let paneId = c.terminal(terminalId)?.paneIds.first, let pane = c.pane(paneId) else { continue }
            return PaneLocation(machineId: m, workspaceId: pane.workspaceId, tabId: pane.tabId, paneId: paneId)
        }
        return nil
    }

    /// A click on an agent's mark (a sidebar row's `marks`): the window shows the agent's pane, its workspace selected,
    /// its tab shown, the pane focused (`jump`). Returns false, nothing moving, when the terminal has no pane here.
    @discardableResult public func showAgentPane(terminalId: String, machineId: String?) -> Bool {
        guard let target = agentPane(terminalId: terminalId, machineId: machineId) else { return false }
        jump(to: target, from: currentLocation)
        return true
    }

    /// The pane in words, as the confirmation shows it.
    func herdrTargetName(_ l: PaneLocation) -> String {
        let c = catalog.catalog(l.machineId)
        return [machineName(l.machineId), workspaceName(c?.workspace(l.workspaceId)), tabName(c?.tab(l.tabId)),
                paneName(l.paneId, machineId: l.machineId)].joined(separator: " › ")
    }
}
