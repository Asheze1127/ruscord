import AppKit

final class Media {
    private static let loaded: Bool = {
        guard let url = Bundle.main.privateFrameworksURL?.appendingPathComponent("PicoScreen.dylib") else { return false }
        // The Swift image stays mapped. Its streams, timers and GPU surfaces are session-owned.
        return dlopen(url.path, RTLD_NOW | RTLD_LOCAL) != nil
    }()

    private var video: PVVideo?
    private var watching = false
    private var picking = false
    private var deadline = Date.distantPast
    private var reduceUntil = Date.distantPast
    private let session: Session

    init(_ session: Session) { self.session = session }

    static func make() -> PVVideo? {
        guard loaded, let type = NSClassFromString("PicoScreen") as? PVVideo.Type else { return nil }
        return type.init(send: { pico_video_in($0, $1, $2) }, receive: { pico_video_out($0, $1, $2) }, game: { pico_game_audio($0, $1) })
    }

    private func begin(watching: Bool) -> PVVideo? {
        guard video == nil else { return nil }
        guard let engine = Media.make() else {
            session.error = "画面共有モジュールを読み込めませんでした。"
            return nil
        }
        self.watching = watching
        video = engine
        engine.stopped = { [weak self] reason in
            self?.stop()
            if !reason.isEmpty { self?.session.error = reason }
        }
        return engine
    }

    func share(quality: Int, audio: Bool) {
        guard let engine = begin(watching: false) else { return }
        picking = true
        engine.picked = { [weak self] in
            guard let self, self.picking, self.session.snapshot()?.state == "connected" else { self?.stop(); return }
            self.picking = false
            self.deadline = Date().addingTimeInterval(15)
            if !self.session.send("share", ["quality": quality, "audio": audio]) { self.stop() }
        }
        engine.pick()
    }

    func watch(track: String) {
        guard begin(watching: true) != nil else { return }
        deadline = Date().addingTimeInterval(15)
        if !session.send("watch", ["track": track]) { stop() }
    }

    func update(_ state: Snapshot) {
        guard let video else { return }
        guard state.state == "connected" else { stop(); return }
        if picking { return }
        guard watching ? state.watching : state.sharing else {
            if deadline < Date() || !state.error.isEmpty { stop() }
            return
        }
        deadline = .distantPast
        if watching { video.watch(); return }
        if state.stats.loss_pct > 2 { reduceUntil = Date().addingTimeInterval(15) }
        video.capture(state.capture, quality: reduceUntil > Date() ? 540 : state.quality, audio: state.game_audio)
    }

    func stop() {
        guard let video else { return }
        video.stop()
        self.video = nil
        if !picking { session.send(watching ? "stop_watch" : "stop_share") }
        picking = false
        deadline = .distantPast
        reduceUntil = .distantPast
    }
}
