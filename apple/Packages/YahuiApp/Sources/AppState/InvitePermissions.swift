import Foundation

/// Which hubs this device may only read: an invite's `permission` is `read`
/// or `control` (the hub enforces it: a read device gets the catalog, no
/// `command.submit` and no `terminal.view.open`). Invite text: a JSON array,
/// one object, or one object per line.
public enum InvitePermissions {
    /// The gateway ids of the invites with read permission only.
    public static func readOnlyGateways(_ text: String) -> Set<String> {
        let data = Data(text.utf8)
        let objects: [Any]
        if let a = try? JSONSerialization.jsonObject(with: data) as? [Any] {
            objects = a
        } else if let o = try? JSONSerialization.jsonObject(with: data) as? [String: Any] {
            objects = [o]
        } else {
            objects = text.split(separator: "\n").compactMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) }
        }
        var read = Set<String>(), control = Set<String>()
        for case let o as [String: Any] in objects {
            guard let g = o["gateway_id"] as? String else { continue }
            if o["permission"] as? String == "read" { read.insert(g) } else { control.insert(g) }
        }
        // Two invites for one hub: the stronger one counts.
        return read.subtracting(control)
    }

    /// A machine is read only when every hub it is reached through (its
    /// selected route, else every route listing it) is a read-only one.
    public static func isReadOnly(routes: [String], readOnly: Set<String>) -> Bool {
        !routes.isEmpty && routes.allSatisfy { readOnly.contains($0) }
    }
}
