import AppKit

/// Opt-in smoke checks with a deterministic signal. No device, credential or socket access.
enum Diagnostics {
    static func run() -> Bool {
        let session = Session()
        guard session.snapshot()?.state == "offline", NSClassFromString("PicoScreen") == nil,
              session.send("loopback"), wait(session, "loopback") else { return false }
        let tone = (0..<960).map { Float(sin(Double($0) * .pi / 48) * 0.2) }
        var out = Array(repeating: Float.zero, count: 960)
        var heard = false
        for _ in 0..<25 {
            pico_input(tone, tone.count)
            Thread.sleep(forTimeInterval: 0.020)
            pico_output(&out, out.count)
            if out.contains(where: { $0 > 0.02 }) { heard = true }
        }
        guard heard, session.send("leave"), wait(session, "offline"),
              NSClassFromString("PicoScreen") == nil else { return false }
        print("Opus loopback OK, video module absent during audio test")
        guard let video = Media.make() else { return false }
        video.stop()
        print("Video bridge can load on demand")
        return true
    }

    private static func wait(_ session: Session, _ state: String) -> Bool {
        for _ in 0..<100 {
            if session.snapshot()?.state == state { return true }
            Thread.sleep(forTimeInterval: 0.01)
        }
        return false
    }
}
