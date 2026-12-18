import AppKit
import AVFoundation
import VideoToolbox

private final class Decoder {
    private var description: CMVideoFormatDescription?
    private var session: VTDecompressionSession?
    private var waitForKey = true
    private var sps = [UInt8]()
    private var pps = [UInt8]()
    private let layer: AVSampleBufferDisplayLayer
    var failed: () -> Void = {}

    init(_ layer: AVSampleBufferDisplayLayer) { self.layer = layer }

    func decode(_ data: [UInt8]) {
        let units = AVC.units(data)
        let picture = units.filter { unit in
            switch (unit.first ?? 0) & 31 {
            case 7: sps = Array(unit); return false
            case 8: pps = Array(unit); return false
            case 5: waitForKey = false; return true
            default: return true
            }
        }
        guard !waitForKey, !picture.isEmpty else { return }
        if !sps.isEmpty && !pps.isEmpty {
            guard let next = format() else { waitForKey = true; return }
            sps = []; pps = []
            if description != next, !configure(next) { failed(); return }
        }
        guard let session, let description,
              let sample = packet(AVC.avcc(picture), format: description) else { return }
        let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample,
                flags: [], infoFlagsOut: nil) { [weak self] result, _, image, _, _ in
            if result == noErr, let image { self?.draw(image) }
        }
        if status != noErr { waitForKey = true }
    }

    private func format() -> CMVideoFormatDescription? {
        guard sps.count <= 4096, pps.count <= 4096 else { return nil }
        let sizes = [sps.count, pps.count]
        return sps.withUnsafeBufferPointer { s in
            pps.withUnsafeBufferPointer { p in
                guard let sequence = s.baseAddress, let picture = p.baseAddress else { return nil }
                var output: CMVideoFormatDescription?
                guard CMVideoFormatDescriptionCreateFromH264ParameterSets(allocator: nil,
                    parameterSetCount: 2, parameterSetPointers: [sequence, picture], parameterSetSizes: sizes,
                    nalUnitHeaderLength: 4, formatDescriptionOut: &output) == noErr,
                    let output, (1...1920).contains(output.dimensions.width),
                    (1...1080).contains(output.dimensions.height) else { return nil }
                return output
            }
        }
    }

    private func configure(_ format: CMVideoFormatDescription) -> Bool {
        if let session { VTDecompressionSessionInvalidate(session) }
        let spec = [kVTVideoDecoderSpecification_RequireHardwareAcceleratedVideoDecoder: true]
        var next: VTDecompressionSession?
        guard VTDecompressionSessionCreate(allocator: nil, formatDescription: format,
            decoderSpecification: spec as CFDictionary, imageBufferAttributes: nil, outputCallback: nil,
            decompressionSessionOut: &next) == noErr else { return false }
        session = next
        description = format
        return true
    }

    private func packet(_ data: [UInt8], format: CMVideoFormatDescription) -> CMSampleBuffer? {
        var block: CMBlockBuffer?
        guard CMBlockBufferCreateWithMemoryBlock(allocator: nil, memoryBlock: nil, blockLength: data.count,
            blockAllocator: nil, customBlockSource: nil, offsetToData: 0, dataLength: data.count, flags: 0,
            blockBufferOut: &block) == noErr, let block,
              CMBlockBufferReplaceDataBytes(with: data, blockBuffer: block, offsetIntoDestination: 0,
                                            dataLength: data.count) == noErr else { return nil }
        var sample: CMSampleBuffer?
        var length = data.count
        guard CMSampleBufferCreateReady(allocator: nil, dataBuffer: block, formatDescription: format,
            sampleCount: 1, sampleTimingEntryCount: 0, sampleTimingArray: nil, sampleSizeEntryCount: 1,
            sampleSizeArray: &length, sampleBufferOut: &sample) == noErr else { return nil }
        return sample
    }

    private func draw(_ image: CVImageBuffer) {
        let renderer = layer.sampleBufferRenderer
        if renderer.requiresFlushToResumeDecoding { renderer.flush() }
        guard renderer.isReadyForMoreMediaData else { return }
        var format: CMVideoFormatDescription?
        var sample: CMSampleBuffer?
        var timing = CMSampleTimingInfo(duration: .invalid,
            presentationTimeStamp: CMClockGetTime(CMClockGetHostTimeClock()), decodeTimeStamp: .invalid)
        guard CMVideoFormatDescriptionCreateForImageBuffer(allocator: nil, imageBuffer: image,
            formatDescriptionOut: &format) == noErr, let format,
            CMSampleBufferCreateReadyWithImageBuffer(allocator: nil, imageBuffer: image, formatDescription: format,
            sampleTiming: &timing, sampleBufferOut: &sample) == noErr, let sample else { return }
        renderer.enqueue(sample)
    }

    func stop() {
        if let session { VTDecompressionSessionInvalidate(session) }
        layer.sampleBufferRenderer.flush(removingDisplayedImage: true, completionHandler: nil)
    }
}

final class Viewer: NSObject, NSWindowDelegate {
    private let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 896, height: 504),
        styleMask: [.titled,.closable,.resizable,.miniaturizable], backing: .buffered, defer: false)
    private let queue = DispatchQueue(label: "app.picovoice.viewer", qos: .userInitiated)
    private var timer: DispatchSourceTimer?
    private var decoder: Decoder?
    private var bytes = [UInt8](repeating: 0, count: 4_194_304)
    var onStop: (String) -> Void = { _ in }

    func start(_ receive: @escaping PVReceive) {
        window.title = "画面を視聴中 — Pico Voice"
        window.isReleasedWhenClosed = false
        window.minSize = NSSize(width: 320, height: 180)
        window.delegate = self
        window.backgroundColor = .black
        let layer = AVSampleBufferDisplayLayer()
        layer.videoGravity = .resizeAspect
        window.contentView?.wantsLayer = true
        window.contentView?.layer = layer
        window.center()
        window.makeKeyAndOrderFront(nil)
        decoder = Decoder(layer)
        decoder?.failed = { [weak self] in
            DispatchQueue.main.async { [weak self] in self?.onStop("ハードウェア H.264 デコーダーを利用できません。") }
        }
        let timer = DispatchSource.makeTimerSource(queue: queue)
        timer.schedule(deadline: .now(), repeating: .milliseconds(16))
        timer.setEventHandler { [weak self] in self?.pull(receive) }
        timer.resume()
        self.timer = timer
    }

    private func pull(_ receive: PVReceive) {
        var tick: UInt32 = 0
        let count = receive(&bytes, bytes.count, &tick)
        guard count > 0, count <= bytes.count else { return }
        decoder?.decode(Array(bytes.prefix(count)))
    }

    func windowWillClose(_ notification: Notification) { onStop("") }

    func stop() {
        timer?.cancel()
        queue.sync { decoder?.stop(); decoder = nil }
        window.delegate = nil
        window.orderOut(nil)
        window.contentView?.layer = nil
    }
}
