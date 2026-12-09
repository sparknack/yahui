import Foundation

// Attachments in the composer (docs/01-overview/01.07-attachments.md):
// the values, the seam over YahuiKit's `AttachmentHandle`
// and `ConversationWatch.attach*`, and the checks made before an upload.

public struct AttachmentInfo: Hashable, Sendable, Codable {
    public var id: String
    /// `upload` or `reference`.
    public var kind: String
    public var name: String
    public var size: UInt64
    public var mime: String?
    public var path: String
    public init(id: String, kind: String, name: String, size: UInt64, mime: String?, path: String) {
        self.id = id; self.kind = kind; self.name = name; self.size = size; self.mime = mime; self.path = path
    }
}

public enum AttachmentState: Hashable, Sendable {
    case preparing, uploading, cancelled
    case ready(AttachmentInfo)
    case failed(code: String, message: String)
}

public struct AttachmentProgress: Hashable, Sendable {
    public var name: String
    public var size: UInt64
    public var sent: UInt64
    public var state: AttachmentState
    public init(name: String, size: UInt64, sent: UInt64, state: AttachmentState) {
        self.name = name; self.size = size; self.sent = sent; self.state = state
    }
}

public struct AttachmentPolicy: Hashable, Sendable {
    public var mimeTypes: [String]
    public var maxBytes: UInt64
    public var maxCount: Int
    public init(mimeTypes: [String] = ["*/*"], maxBytes: UInt64 = 20 * 1024 * 1024, maxCount: Int = 10) {
        self.mimeTypes = mimeTypes; self.maxBytes = maxBytes; self.maxCount = maxCount
    }
}

/// One attachment being made (`AttachmentHandle`).
public protocol AttachmentUpload: AnyObject, Sendable {
    func progress() -> AttachmentProgress
    /// The next change; nil once settled.
    func next() async -> AttachmentProgress?
    func cancel()
}

extension ConversationHandle {
    public func attachmentPolicy() -> AttachmentPolicy? { nil }
    public func attachFile(path: String) throws -> any AttachmentUpload {
        throw ChatSendError(code: "not_supported", message: "this conversation takes no attachments")
    }
    public func attachBytes(name: String, data: Data) throws -> any AttachmentUpload {
        throw ChatSendError(code: "not_supported", message: "this conversation takes no attachments")
    }
    public func sendPrompt(_ text: String, attachments: [String]) async throws -> SentValue {
        if attachments.isEmpty { return try await sendPrompt(text) }
        throw ChatSendError(code: "not_supported", message: "this conversation takes no attachments")
    }
}

/// The checks before an upload starts, in words (01.07 Limits).
public enum AttachmentLimits {
    /// Why a file of `size` cannot be added next to `count` others (nil: it can).
    public static func refusal(size: UInt64, count: Int, policy: AttachmentPolicy) -> String? {
        if count >= policy.maxCount { return L10n.t("attach.tooMany", policy.maxCount) }
        if size > policy.maxBytes { return L10n.t("attach.tooLarge", ByteCountFormatter.string(fromByteCount: Int64(policy.maxBytes), countStyle: .file)) }
        if size == 0 { return L10n.t("attach.empty") }
        return nil
    }

    /// A refusal code in words.
    public static func text(_ code: String, _ message: String = "") -> String {
        switch code {
        case "too_large": return L10n.t("attach.tooLarge", "20 MB")
        case "too_many": return L10n.t("attach.tooMany", 10)
        case "store_full": return L10n.t("attach.storeFull")
        case "binding_changed": return L10n.t("attach.bindingChanged")
        case "attachment_expired", "attachment_unknown": return L10n.t("attach.expired")
        case "not_found", "read_failed": return L10n.t("attach.unreadable")
        case "permission_denied": return L10n.t("attach.permission")
        case "not_regular_file": return L10n.t("attach.notFile")
        case "no_route", "offline", "connection_lost": return L10n.t("attach.offline")
        case "forbidden": return L10n.t("attach.forbidden")
        case "not_supported", "protocol_unavailable": return L10n.t("attach.unsupported")
        case "digest_mismatch", "attachment_incomplete": return L10n.t("attach.incomplete")
        case "cancelled": return L10n.t("attach.cancelled")
        default: return L10n.t("attach.failed", code)
        }
    }
}
