import Foundation

enum Registration {
    static func origin(_ input: String) -> String? {
        let raw = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let url = URLComponents(string: raw), url.scheme?.lowercased() == "https",
              let host = url.host?.lowercased(), !host.isEmpty,
              host.unicodeScalars.allSatisfy({ validHost.contains($0) }),
              url.user == nil, url.password == nil, url.query == nil, url.fragment == nil,
              ["", "/"].contains(url.path), (1...65535).contains(url.port ?? 443)
        else { return nil }
        return "https://" + host + (url.port.map { ":\($0)" } ?? "")
    }

    private static let validHost = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyz0123456789.-")

    static func name(_ input: String) -> String? {
        let value = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard (1...32).contains(value.unicodeScalars.count),
              value.rangeOfCharacter(from: .controlCharacters) == nil else { return nil }
        return value
    }
}
