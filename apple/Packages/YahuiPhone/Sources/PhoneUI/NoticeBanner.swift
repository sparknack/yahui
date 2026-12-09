#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import SwiftUI

/// iPhone and iPad: the notice over the top of the window (`PhoneNotice`).
/// The toasts the shared model raises, one at a time, in a glass card that
/// goes by itself; VoiceOver reads each one out as it appears. At the top, so
/// the composer and the keyboard stay clear.
struct NoticeBanner: View {
    let center: ToastCenter
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.accessibilityVoiceOverEnabled) private var voiceOver

    var body: some View {
        let shown = PhoneNotice.current(center)
        VStack {
            if let t = shown {
                NoticeCard(toast: t, center: center)
                    .id(t.id)
                    .transition(reduceMotion ? .opacity : .move(edge: .top).combined(with: .opacity))
                    .task(id: PhoneNotice.key(t)) {
                        AccessibilityNotification.Announcement(t.message).post()
                        guard let d = PhoneNotice.duration(t.level, voiceOver: voiceOver) else { return }
                        try? await Task.sleep(for: d)
                        if !Task.isCancelled { center.dismiss(t.id) }
                    }
            }
        }
        .frame(maxWidth: 520)
        .padding(.horizontal, 12)
        .padding(.top, 4)
        .animation(reduceMotion ? nil : .snappy, value: shown?.id)
    }
}

private struct NoticeCard: View {
    let toast: Toast
    let center: ToastCenter
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .center, spacing: 10) {
            Group {
                switch toast.level {
                case .progress: ProgressView()
                case .info: Image(systemName: "info.circle.fill").foregroundStyle(theme.color(.nativeAccent))
                case .error: Image(systemName: "exclamationmark.circle.fill").foregroundStyle(theme.color(.danger))
                }
            }
            .font(.title3)
            .accessibilityHidden(true)
            Text(toast.message)
                .font(.subheadline)
                .lineLimit(4)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            // Copy Details is for bug reports on the Mac; a notice that goes by itself keeps the others.
            ForEach(toast.actions.filter { $0.kind != .copyDetails }) { a in
                Button(a.title) { center.perform(a, on: toast.id) }
                    .font(.subheadline.weight(.semibold))
                    .frame(minHeight: 44)
                    .accessibilityIdentifier("notice.action.\(a.kind.rawValue)")
            }
            Button { center.dismiss(toast.id) } label: {
                Image(systemName: "xmark").font(.footnote.weight(.semibold)).frame(width: 44, height: 44)
            }
            .buttonStyle(.plain)
            .foregroundStyle(.secondary)
            .accessibilityLabel(L10n.t("toast.action.dismiss"))
        }
        .padding(.leading, 14)
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 22))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("notice")
    }
}
#endif
