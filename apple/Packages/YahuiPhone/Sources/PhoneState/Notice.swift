import AppState
import Foundation

/// iPhone and iPad: the window's notice. It shows the toasts the shared model
/// raises (a refused agent launch, a tab or pane that could not be created,
/// a refused management command), with the Mac's words: one at a time, the
/// newest first, at the top so it never covers the composer. Unlike the
/// Mac's toast, a failure also goes by itself; a progress notice stays until
/// its command settles (the model replaces or removes it).
public enum PhoneNotice {
    /// The notice shown now: the newest toast; the older ones follow when it goes.
    @MainActor public static func current(_ center: ToastCenter) -> Toast? { center.toasts.last }

    /// How long a notice shows; nil: until the model replaces or removes it.
    /// With VoiceOver on it stays longer (it is read out first).
    public static func duration(_ level: Toast.Level, voiceOver: Bool = false) -> Duration? {
        switch level {
        case .progress: nil
        case .info: .seconds(voiceOver ? 10 : 4)
        case .error: .seconds(voiceOver ? 12 : 6)
        }
    }

    /// What the shown notice's timer and announcement follow: a toast replaced
    /// in place (same id, new level or words) starts again.
    public static func key(_ t: Toast) -> String { "\(t.id)|\(t.level)|\(t.message)" }
}
