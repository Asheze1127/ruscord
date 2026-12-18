/// H.264 access units. Cap segment count to bound allocations on hostile input.
enum AVC {
    static let prefix: [UInt8] = [0, 0, 0, 1]

    static func units(_ bytes: [UInt8]) -> [ArraySlice<UInt8>] {
        var parts: [ArraySlice<UInt8>] = []
        var start: Int?
        var zeros = 0
        for (index, byte) in bytes.enumerated() {
            if byte == 0 { zeros += 1; continue }
            if zeros >= 2 && byte == 1 {
                if let start, start < index - zeros {
                    guard parts.count < 1024 else { return [] }
                    parts.append(bytes[start..<(index - zeros)])
                }
                start = index + 1
            }
            zeros = 0
        }
        if let start, start < bytes.count { parts.append(bytes[start...]) }
        return parts
    }

    static func avcc(_ parts: [ArraySlice<UInt8>]) -> [UInt8] {
        var bytes: [UInt8] = []
        bytes.reserveCapacity(parts.reduce(0) { $0 + $1.count + 4 })
        for part in parts {
            withUnsafeBytes(of: UInt32(part.count).bigEndian) { bytes.append(contentsOf: $0) }
            bytes.append(contentsOf: part)
        }
        return bytes
    }

    static func annexB(_ data: [UInt8], header: Int, parameters: [[UInt8]] = []) -> [UInt8]? {
        guard !data.isEmpty, [1,2,4].contains(header) else { return nil }
        var bytes: [UInt8] = []
        bytes.reserveCapacity(data.count + 128)
        for p in parameters {
            bytes.append(contentsOf: prefix)
            bytes.append(contentsOf: p)
        }
        var offset = 0
        while offset < data.count {
            guard offset + header <= data.count else { return nil }
            let size = data[offset..<(offset + header)].reduce(0) { ($0 << 8) | Int($1) }
            offset += header
            guard size > 0, offset + size <= data.count else { return nil }
            bytes.append(contentsOf: prefix)
            bytes.append(contentsOf: data[offset..<(offset + size)])
            offset += size
        }
        return bytes
    }
}
