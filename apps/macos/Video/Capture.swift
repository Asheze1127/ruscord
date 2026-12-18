import ScreenCaptureKit

/// The stream and compression session exist only while the room has viewers.
final class Capture: NSObject, SCStreamOutput, SCStreamDelegate {
    private let queue = DispatchQueue(label: "app.picovoice.encode", qos: .userInitiated)
    private var stream: SCStream?
    private var encoder: Encoder?
    private let game: PVGame
    private var active = true
    var onFailure: (String) -> Void = { _ in }

    init(game: @escaping PVGame) { self.game = game }

    func start(_ filter: SCContentFilter, quality: Int, audio: Bool, send: @escaping PVSend) {
        let config = SCStreamConfiguration()
        config.width = quality == 1080 ? 1920 : 1280
        config.height = quality == 1080 ? 1080 : 720
        config.pixelFormat = kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange
        config.minimumFrameInterval = CMTime(value: 1, timescale: quality < 720 ? 15 : 30)
        config.scalesToFit = true
        config.preservesAspectRatio = true
        config.queueDepth = 3
        config.capturesAudio = audio
        config.excludesCurrentProcessAudio = true
        config.sampleRate = 48_000
        config.channelCount = 1
        let next = SCStream(filter: filter, configuration: config, delegate: self)
        stream = next
        queue.async { [weak self] in self?.begin(next, quality: quality, audio: audio, send: send) }
    }

    private func begin(_ next: SCStream, quality: Int, audio: Bool, send: @escaping PVSend) {
        encoder = Encoder(quality: quality, send: send, queue: queue) { [weak self] in
            self?.fail("H.264 の変換に失敗したため、共有を停止しました。")
        }
        guard encoder != nil else { fail("ハードウェア H.264 エンコーダーを利用できません。"); return }
        do {
            try next.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
            if audio { try next.addStreamOutput(self, type: .audio, sampleHandlerQueue: queue) }
            next.startCapture { [weak self] error in
                if error != nil { self?.fail("画面の取得に失敗しました。共有元と録画の権限を確認してください。") }
            }
        } catch { fail(audio ? "共有音声を利用できません。音声をオフにして再試行してください。" : "共有を開始できません。") }
    }

    func stop() {
        queue.sync {
            active = false
            stream?.stopCapture(completionHandler: nil)
            stream = nil
            encoder?.stop()
            encoder = nil
        }
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        fail("macOS が画面の取得を停止しました。")
    }

    private func fail(_ message: String) {
        DispatchQueue.main.async { [weak self] in self?.onFailure(message) }
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sample: CMSampleBuffer, of type: SCStreamOutputType) {
        guard active, sample.isValid, sample.dataReadiness == .ready else { return }
        if type == .screen {
            guard let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
                as? [[SCStreamFrameInfo: Any]], let status = attachments.first?[.status] as? Int,
                status == SCFrameStatus.complete.rawValue, let image = sample.imageBuffer else { return }
            encoder?.encode(image)
        } else if type == .audio {
            audio(sample)
        }
    }

    private func audio(_ sample: CMSampleBuffer) {
        guard let format = sample.formatDescription?.audioStreamBasicDescription,
              format.mFormatID == kAudioFormatLinearPCM, format.mSampleRate == 48_000,
              format.mChannelsPerFrame == 1, format.mFormatFlags & kAudioFormatFlagIsFloat != 0,
              format.mBitsPerChannel == 32 else {
            fail("このゲーム音声の形式には対応していません。"); return
        }
        var list = AudioBufferList()
        var block: CMBlockBuffer?
        let status = CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(sample, bufferListSizeNeededOut: nil,
            bufferListOut: &list, bufferListSize: MemoryLayout<AudioBufferList>.size,
            blockBufferAllocator: nil, blockBufferMemoryAllocator: nil, flags: 0, blockBufferOut: &block)
        guard status == noErr, let data = list.mBuffers.mData else { return }
        withExtendedLifetime(block) {
            let count = Int(list.mBuffers.mDataByteSize) / 4
            for offset in stride(from: 0, to: count, by: 8192) {
                game(data.assumingMemoryBound(to: Float.self) + offset, min(8192, count - offset))
            }
        }
    }
}
