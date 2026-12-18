import AppKit
import ScreenCaptureKit

@objc(PicoScreen)
final class Video: NSObject, PVVideo, SCContentSharingPickerObserver {
    private let send: PVSend
    private let receive: PVReceive
    private let game: PVGame
    private var filter: SCContentFilter?
    private var picker: SCContentSharingPicker?
    private var stream: Capture?
    private var viewer: Viewer?
    private var quality = 0
    var picked: () -> Void = {}
    var stopped: (String) -> Void = { _ in }

    required init(send: @escaping PVSend, receive: @escaping PVReceive, game: @escaping PVGame) {
        self.send = send
        self.receive = receive
        self.game = game
    }

    func pick() {
        let controller = SCContentSharingPicker.shared
        var config = SCContentSharingPickerConfiguration()
        config.allowedPickerModes = [.singleDisplay, .singleWindow]
        config.allowsChangingSelectedContent = false
        if let id = Bundle.main.bundleIdentifier { config.excludedBundleIDs = [id] }
        controller.defaultConfiguration = config
        controller.add(self)
        controller.isActive = true
        picker = controller
        controller.present()
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didCancelFor stream: SCStream?) {
        DispatchQueue.main.async { [weak self] in self?.stopped("") }
    }

    func contentSharingPickerStartDidFailWithError(_ error: Error) {
        DispatchQueue.main.async { [weak self] in self?.stopped("共有元を選択できません。画面収録の権限を確認してください。") }
    }

    func contentSharingPicker(_ picker: SCContentSharingPicker, didUpdateWith filter: SCContentFilter, for stream: SCStream?) {
        DispatchQueue.main.async { [weak self] in
            guard let self, self.picker != nil, self.filter == nil else { return }
            self.filter = filter
            self.picked()
        }
    }

    func capture(_ active: Bool, quality: Int, audio: Bool) {
        if !active || self.quality != quality {
            stream?.stop()
            stream = nil
        }
        guard active, stream == nil, let filter else { return }
        self.quality = quality
        let capture = Capture(game: game)
        capture.onFailure = { [weak self, weak capture] reason in
            if let capture, self?.stream === capture { self?.stopped(reason) }
        }
        stream = capture
        capture.start(filter, quality: quality, audio: audio, send: send)
    }

    func watch() {
        guard viewer == nil else { return }
        viewer = Viewer()
        viewer?.onStop = { [weak self] reason in self?.stopped(reason) }
        viewer?.start(receive)
    }

    func stop() {
        stream?.stop()
        stream = nil
        filter = nil
        picker?.remove(self)
        picker?.isActive = false
        picker = nil
        viewer?.stop()
        viewer = nil
        picked = {}
        stopped = { _ in }
    }
}
