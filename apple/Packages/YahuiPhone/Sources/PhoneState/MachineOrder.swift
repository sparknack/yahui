import AppState
import Foundation

/// Settings › Machines lists the machines in the Machines tab's order and a
/// drag there reorders that tab. The order is the
/// client's own preference (`SidebarPreferences.machineOrder`, saved on this
/// device with the other settings): the saved machines first, the others
/// after them in the hub's order (the projection's rule 4).
public enum MachineOrder {
    /// `machines` in the projection's machine order `order`; a machine the
    /// projection does not have yet follows in its own place in `machines`.
    public static func sorted(_ machines: [MachineInfo], as order: [String]) -> [MachineInfo] {
        let rank = Dictionary(order.enumerated().map { ($0.element, $0.offset) }, uniquingKeysWith: { a, _ in a })
        return machines.enumerated()
            .sorted { (rank[$0.element.id] ?? order.count + $0.offset, $0.offset) < (rank[$1.element.id] ?? order.count + $1.offset, $1.offset) }
            .map(\.element)
    }

    /// A drag in the list `ids` (List's `onMove`: the rows at `source`
    /// dropped before the row at `destination`, counted before the move) as
    /// the move `SidebarStore.moveMachine` makes: the machine and the one it
    /// now goes before (nil: the end). Nil when nothing moves.
    public static func move(_ ids: [String], from source: IndexSet, to destination: Int) -> (id: String, before: String?)? {
        guard let i = source.first, source.count == 1, ids.indices.contains(i), destination != i, destination != i + 1 else { return nil }
        return (ids[i], destination < ids.count ? ids[destination] : nil)
    }
}
