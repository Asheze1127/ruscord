import AVFAudio
import AudioToolbox
import CoreAudio

struct Device {
    let name: String
    let id: String

    static func list(input: Bool) -> [Device] {
        var address = property(kAudioHardwarePropertyDevices)
        let system = AudioObjectID(kAudioObjectSystemObject)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size) == noErr, size > 0 else { return [] }
        var objects = [AudioObjectID](repeating: 0, count: Int(size) / MemoryLayout<AudioObjectID>.size)
        guard AudioObjectGetPropertyData(system, &address, 0, nil, &size, &objects) == noErr else { return [] }
        var streams = property(kAudioDevicePropertyStreams)
        streams.mScope = input ? kAudioDevicePropertyScopeInput : kAudioDevicePropertyScopeOutput
        return objects.compactMap { device in
            guard AudioObjectGetPropertyDataSize(device, &streams, 0, nil, &size) == noErr, size > 0,
                  let id = label(device, kAudioDevicePropertyDeviceUID),
                  let name = label(device, kAudioObjectPropertyName) else { return nil }
            return Device(name: name, id: id)
        }
    }

    static func property(_ selector: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal,
                                   mElement: kAudioObjectPropertyElementMain)
    }

    private static func label(_ id: AudioObjectID, _ selector: AudioObjectPropertySelector) -> String? {
        var address = property(selector)
        var property: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout.size(ofValue: property))
        guard AudioObjectGetPropertyData(id, &address, 0, nil, &size, &property) == noErr else { return nil }
        return property?.takeRetainedValue() as String?
    }
}

// Noncapturing C callbacks. Buffers belong to AudioQueue until synchronous disposal.
// No Swift containers, logging, locks, or calls to UI code in the audio callbacks.
private let record: AudioQueueInputCallback = { _, queue, buffer, _, _, _ in
    let data = buffer.pointee.mAudioData.assumingMemoryBound(to: Float.self)
    pico_input(data, Int(buffer.pointee.mAudioDataByteSize) / 4)
    AudioQueueEnqueueBuffer(queue, buffer, 0, nil)
}

private let play: AudioQueueOutputCallback = { _, queue, buffer in
    let data = buffer.pointee.mAudioData.assumingMemoryBound(to: Float.self)
    pico_output(data, Int(buffer.pointee.mAudioDataBytesCapacity) / 4)
    buffer.pointee.mAudioDataByteSize = buffer.pointee.mAudioDataBytesCapacity
    AudioQueueEnqueueBuffer(queue, buffer, 0, nil)
}

private final class Stream {
    private let queue: AudioQueueRef

    init?(input: Bool, id: String) {
        var format = AudioStreamBasicDescription(mSampleRate: 48_000, mFormatID: kAudioFormatLinearPCM,
            mFormatFlags: kAudioFormatFlagsNativeFloatPacked, mBytesPerPacket: 4, mFramesPerPacket: 1,
            mBytesPerFrame: 4, mChannelsPerFrame: 1, mBitsPerChannel: 32, mReserved: 0)
        var ref: AudioQueueRef?
        let status = input ? AudioQueueNewInput(&format, record, nil, nil, nil, 0, &ref)
                           : AudioQueueNewOutput(&format, play, nil, nil, nil, 0, &ref)
        guard status == noErr, let ref else { return nil }
        queue = ref
        if !id.isEmpty {
            let value = id as CFString
            var uid = Unmanaged.passUnretained(value)
            let status = withExtendedLifetime(value) {
                AudioQueueSetProperty(ref, kAudioQueueProperty_CurrentDevice, &uid,
                                      UInt32(MemoryLayout<Unmanaged<CFString>>.size))
            }
            guard status == noErr else { return nil }
        }
        for _ in 0..<3 {
            var buffer: AudioQueueBufferRef?
            let bytes: UInt32 = 480 * 4
            guard AudioQueueAllocateBuffer(ref, bytes, &buffer) == noErr, let buffer else { return nil }
            memset(buffer.pointee.mAudioData, 0, Int(bytes))
            buffer.pointee.mAudioDataByteSize = bytes
            guard AudioQueueEnqueueBuffer(ref, buffer, 0, nil) == noErr else { return nil }
        }
        guard AudioQueueStart(ref, nil) == noErr else { return nil }
    }

    var running: Bool {
        var value: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        return AudioQueueGetProperty(queue, kAudioQueueProperty_IsRunning, &value, &size) == noErr && value != 0
    }

    deinit {
        AudioQueueStop(queue, true)
        AudioQueueDispose(queue, true)
    }
}

final class Devices {
    private var input: Stream?
    private var output: Stream?
    private var waiting = false
    private var requested = false
    private var nextCheck = Date.distantPast
    var changed: (() -> Void)?
    var error = ""

    init() {
        var address = Device.property(kAudioHardwarePropertyDevices)
        AudioObjectAddPropertyListenerBlock(AudioObjectID(kAudioObjectSystemObject), &address, .main) {
            [weak self] _, _ in self?.reset(); self?.changed?()
        }
    }

    func reset() {
        input = nil
        output = nil
        error = ""
        nextCheck = .distantPast
    }

    func update(active: Bool) {
        if !active {
            if requested { reset() }
            requested = false
            return
        }
        requested = true
        guard !waiting, nextCheck <= Date() else { return }
        nextCheck = Date().addingTimeInterval(2)
        if output?.running != true {
            output = Stream(input: false, id: UserDefaults.standard.string(forKey: "output") ?? "")
        }
        switch AVAudioApplication.shared.recordPermission {
        case .granted:
            if input?.running != true {
                input = Stream(input: true, id: UserDefaults.standard.string(forKey: "input") ?? "")
            }
            error = input == nil || output == nil ? "音声機器に接続できません。設定を確認してください（再試行中）。" : ""
        case .undetermined:
            waiting = true
            AVAudioApplication.requestRecordPermission { [weak self] _ in
                DispatchQueue.main.async {
                    self?.waiting = false
                    self?.nextCheck = .distantPast
                }
            }
        default:
            input = nil
            error = "システム設定 › プライバシーとセキュリティでマイクを許可してください。"
        }
    }
}
