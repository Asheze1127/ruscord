import VideoToolbox
import Foundation

/// Access only on the stream's serial queue. Reject CPU fallback.
final class Encoder {
    private let session: VTCompressionSession
    private let send: PVSend
    private let queue: DispatchQueue
    private let failed: () -> Void
    private var pending = 0
    private var stopped = false
    private var force = true
    private var last: CVImageBuffer?
    private var lastAt = 0.0
    private var refresh: DispatchSourceTimer?

    init?(quality: Int, send: @escaping PVSend, queue: DispatchQueue, failed: @escaping () -> Void) {
        let hd = quality == 1080
        var ref: VTCompressionSession?
        let spec = [kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder: true]
        guard VTCompressionSessionCreate(allocator: nil, width: hd ? 1920 : 1280, height: hd ? 1080 : 720,
              codecType: kCMVideoCodecType_H264, encoderSpecification: spec as CFDictionary,
              imageBufferAttributes: nil, compressedDataAllocator: nil, outputCallback: nil,
              refcon: nil, compressionSessionOut: &ref) == noErr, let ref else { return nil }
        session = ref
        self.queue = queue
        self.send = send
        self.failed = failed
        let fps = quality < 720 ? 15 : 30
        let rate = hd ? 3_000_000 : (fps == 15 ? 900_000 : 1_500_000)
        let config: [CFString: Any] = [
            kVTCompressionPropertyKey_ProfileLevel: kVTProfileLevel_H264_Baseline_AutoLevel,
            kVTCompressionPropertyKey_RealTime: true,
            kVTCompressionPropertyKey_AllowFrameReordering: false,
            kVTCompressionPropertyKey_AverageBitRate: rate,
            kVTCompressionPropertyKey_ExpectedFrameRate: fps,
            kVTCompressionPropertyKey_MaxKeyFrameInterval: fps,
            kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration: 1.0,
        ]
        guard VTSessionSetProperties(ref, propertyDictionary: config as CFDictionary) == noErr,
              VTCompressionSessionPrepareToEncodeFrames(ref) == noErr else { return nil }
        // ScreenCaptureKit omits unchanged frames. A late subscriber still needs an IDR.
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now() + 1, repeating: .milliseconds(500))
        timer.setEventHandler { [weak self] in self?.repeatStatic() }
        timer.resume()
        refresh = timer
    }

    private func repeatStatic() {
        guard let last, ProcessInfo.processInfo.systemUptime - lastAt > 0.75 else { return }
        force = true
        encode(last)
    }

    func stop() {
        stopped = true
        refresh?.cancel()
        last = nil
        VTCompressionSessionInvalidate(session)
    }

    func encode(_ image: CVImageBuffer) {
        guard !stopped, pending < 3 else { return }
        last = image
        lastAt = ProcessInfo.processInfo.systemUptime
        let pts = CMTime(seconds: lastAt, preferredTimescale: 90_000)
        let tick = UInt32(truncatingIfNeeded: pts.value)
        let options = force ? [kVTEncodeFrameOptionKey_ForceKeyFrame: true] as CFDictionary : nil
        force = false
        pending += 1
        let status = VTCompressionSessionEncodeFrame(session, imageBuffer: image, presentationTimeStamp: pts,
            duration: .invalid, frameProperties: options, infoFlagsOut: nil) { [weak self] result, flags, sample in
            self?.queue.async { [weak self] in
                self?.finish(result, flags, sample, tick)
            }
        }
        if status != noErr { pending -= 1; failed() }
    }

    private func finish(_ result: OSStatus, _ flags: VTEncodeInfoFlags, _ sample: CMSampleBuffer?, _ tick: UInt32) {
        pending -= 1
        guard !stopped, !flags.contains(.frameDropped) else { return }
        guard result == noErr, let sample, let bytes = packet(sample) else { failed(); return }
        force = send(bytes, bytes.count, tick) == 1
    }

    private func packet(_ sample: CMSampleBuffer) -> [UInt8]? {
        guard let block = sample.dataBuffer, let format = sample.formatDescription else { return nil }
        let length = CMBlockBufferGetDataLength(block)
        guard (1...4_194_304).contains(length) else { return nil }
        var data = [UInt8](repeating: 0, count: length)
        guard CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: length, destination: &data) == noErr else { return nil }
        var count = 0
        var header: Int32 = 0
        guard CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format, parameterSetIndex: 0,
            parameterSetPointerOut: nil, parameterSetSizeOut: nil, parameterSetCountOut: &count,
            nalUnitHeaderLengthOut: &header) == noErr else { return nil }
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
        let first = (attachments as? [[CFString: Any]])?.first
        if first?[kCMSampleAttachmentKey_NotSync] as? Bool == true {
            return AVC.annexB(data, header: Int(header))
        }
        var parameters: [[UInt8]] = []
        for index in 0..<count {
            var ptr: UnsafePointer<UInt8>?
            var size = 0
            guard CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format, parameterSetIndex: index,
                parameterSetPointerOut: &ptr, parameterSetSizeOut: &size, parameterSetCountOut: nil,
                nalUnitHeaderLengthOut: nil) == noErr, let ptr else { return nil }
            parameters.append(Array(UnsafeBufferPointer(start: ptr, count: size)))
        }
        return AVC.annexB(data, header: Int(header), parameters: parameters)
    }
}
