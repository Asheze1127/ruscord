import Foundation
import Security

struct Snapshot: Decodable {
    let state, error, device_id, room: String
    let mute, deafen, audio, sharing, capture, watching, game_audio: Bool
    let quality: Int
    let rooms: [Room]
    let stats: Stats

    struct Room: Decodable, Equatable {
        let room_id, name: String
        let members: [Member]
        let tracks: [Track]
    }
    struct Member: Decodable, Equatable {
        let device_id, display_name: String
        let mute, deafen, speaking: Bool
    }
    struct Track: Decodable, Equatable {
        let id, kind, owner_device_id: String
        let viewers: Int
    }
    struct Stats: Codable {
        let rtt_ms, jitter_ms, loss_pct: Double
        let sent, received: UInt64

        var label: String {
            String(format: "RTT %.0f ms    ジッタ %.1f ms    損失 %.1f%%    ↑ %@    ↓ %@",
                   rtt_ms, jitter_ms, loss_pct, bytes(sent), bytes(received))
        }

        private func bytes(_ count: UInt64) -> String {
            ByteCountFormatter.string(fromByteCount: Int64(clamping: count), countStyle: .file)
        }
    }

    var selected: Room? { rooms.first { $0.room_id == room } }
    var screen: Track? { selected?.tracks.first { $0.kind == "screen" } }
    var status: String {
        switch state {
        case "ready": return "待機中"
        case "connecting": return "接続中…"
        case "connected": return "通話中"
        case "loopback": return "マイクテスト中"
        case "reconnecting": return "再接続中…"
        default: return "オフライン"
        }
    }
}

private struct Credential: Decodable {
    let endpoint, refresh: String
}

private enum Vault {
    private static func query(_ origin: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "app.picovoice.client.refresh",
         kSecAttrAccount as String: origin]
    }

    static func save(_ origin: String, token: String) -> Bool {
        let record = query(origin)
        let data = [kSecValueData as String: Data(token.utf8)]
        let result = SecItemUpdate(record as CFDictionary, data as CFDictionary)
        if result == errSecItemNotFound {
            var item = record
            item[kSecValueData as String] = Data(token.utf8)
            item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            return SecItemAdd(item as CFDictionary, nil) == errSecSuccess
        }
        return result == errSecSuccess
    }

    static func load(_ origin: String) -> String? {
        var record = query(origin)
        record[kSecReturnData as String] = true
        var response: CFTypeRef?
        guard SecItemCopyMatching(record as CFDictionary, &response) == errSecSuccess,
              let bytes = response as? Data else { return nil }
        return String(data: bytes, encoding: .utf8)
    }

    static func remove(_ origin: String) -> Bool {
        let status = SecItemDelete(query(origin) as CFDictionary)
        return status == errSecSuccess || status == errSecItemNotFound
    }
}

final class Session {
    private let decoder = JSONDecoder()
    private var buffer = [CChar](repeating: 0, count: 65536)
    private var nextVaultCheck = Date.distantPast
    private var signedOut = false
    var error = ""
    var origin: String { UserDefaults.standard.string(forKey: "origin") ?? "" }

    func resume() {
        guard Registration.origin(origin) == origin, let token = Vault.load(origin) else { return }
        send("resume", ["endpoint": origin, "refresh": token])
    }

    func logout() {
        guard send("logout") else { return }
        signedOut = true
        if !Vault.remove(origin) { error = "キーチェーンから認証情報を削除できませんでした。" }
        UserDefaults.standard.removeObject(forKey: "origin")
    }

    func persist(force: Bool = false) {
        guard force || nextVaultCheck <= Date() else { return }
        nextVaultCheck = Date().addingTimeInterval(1)
        var data = [CChar](repeating: 0, count: 4096)
        let count = pico_take_refresh(&data, data.count)
        guard count > 0, !signedOut else { return }
        guard let credentials = try? decoder.decode(Credential.self, from: Data(bytes: data, count: count)),
              Registration.origin(credentials.endpoint) == credentials.endpoint,
              Vault.save(credentials.endpoint, token: credentials.refresh) else {
            error = "認証情報をキーチェーンに保存できません。次回は再登録が必要です。"
            return
        }
        UserDefaults.standard.set(credentials.endpoint, forKey: "origin")
    }

    @discardableResult
    func send(_ op: String, _ fields: [String: Any] = [:]) -> Bool {
        var body = fields
        body["op"] = op
        guard let json = try? JSONSerialization.data(withJSONObject: body),
              let command = String(data: json, encoding: .utf8), pico_command(command) == 1 else {
            error = "操作を受け付けられませんでした。入力と接続を確認してください。"
            return false
        }
        if op == "login" { signedOut = false }
        return true
    }

    func snapshot() -> Snapshot? {
        let count = pico_snapshot(&buffer, buffer.count)
        guard count > 0 else { return nil }
        return try? decoder.decode(Snapshot.self, from: Data(bytes: buffer, count: count))
    }
}
