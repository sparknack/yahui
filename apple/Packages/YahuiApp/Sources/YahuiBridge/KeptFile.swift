import Foundation
import YahuiFFI

/// The file of what a start shows before the hubs answer (`LiveClient`'s `keptPath`; the client
/// library's kept state, 01.01 §6.5): data the user has seen, so it is kept as the other device files
/// are. The library replaces the file whole (a new file, then a rename), so the attributes go on its
/// folder: left out of backups, and on iOS readable after the first unlock (files made in the folder
/// take its protection).
public enum KeptFile {
    /// `path` with its folder made and marked; nil when the folder cannot be made (nothing is kept).
    public static func prepared(_ path: String) -> String? {
        var folder = URL(fileURLWithPath: path).deletingLastPathComponent()
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            #if os(iOS)
            try FileManager.default.setAttributes([.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication],
                                                  ofItemAtPath: folder.path)
            #endif
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try folder.setResourceValues(values)
        } catch {
            return nil
        }
        return path
    }

    /// Keeps in the file only what the hubs `gatewayIds` listed (an unpair; also the last hub's, when
    /// no client runs to do it).
    public static func retainHubs(path: String, gatewayIds: [String]) {
        keptRetainHubs(path: path, gatewayIds: gatewayIds)
    }
}
