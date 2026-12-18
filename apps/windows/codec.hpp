#pragma once
#include "gpu.hpp"
#include <icodecapi.h>
#include <codecapi.h>
#include <wmcodecdsp.h>
#include <cstring>
#include <functional>
#include <utility>

namespace pico {
using Sample = com_ptr<IMFSample>;
constexpr DWORD max_frame = 4 * 1024 * 1024;

struct Locked {
    IMFMediaBuffer* buffer;
    BYTE* data{};
    DWORD size{};
    explicit Locked(IMFMediaBuffer* b) : buffer(b) {
        check_hresult(buffer->Lock(&data, nullptr, &size));
    }
    ~Locked() { buffer->Unlock(); }
};

inline Sample sample_with(IMFMediaBuffer* b) {
    Sample s;
    check_hresult(MFCreateSample(s.put()));
    check_hresult(s->AddBuffer(b));
    return s;
}

inline com_ptr<IMFMediaType> media(REFGUID format, Size size = {}, unsigned fps = 30) {
    com_ptr<IMFMediaType> type;
    check_hresult(MFCreateMediaType(type.put()));
    check_hresult(type->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video));
    check_hresult(type->SetGUID(MF_MT_SUBTYPE, format));
    if (size.width) {
        check_hresult(MFSetAttributeSize(type.get(), MF_MT_FRAME_SIZE, size.width, size.height));
        check_hresult(MFSetAttributeRatio(type.get(), MF_MT_FRAME_RATE, fps, 1));
        check_hresult(MFSetAttributeRatio(type.get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1));
        check_hresult(type->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive));
    }
    return type;
}

struct Transform {
    com_ptr<IMFTransform> codec;

    void message(MFT_MESSAGE_TYPE type, ULONG_PTR value = 0) {
        check_hresult(codec->ProcessMessage(type, value));
    }

    void begin() {
        message(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING);
        message(MFT_MESSAGE_NOTIFY_START_OF_STREAM);
    }

    void bind(const Graphics& gpu) {
        message(MFT_MESSAGE_SET_D3D_MANAGER, reinterpret_cast<ULONG_PTR>(gpu.manager.get()));
    }

    void push(Sample sample, LONGLONG time, unsigned fps = 30) {
        check_hresult(sample->SetSampleTime(time));
        check_hresult(sample->SetSampleDuration(10000000 / fps));
        check_hresult(codec->ProcessInput(0, sample.get(), 0));
    }

    HRESULT pull(Sample& sample, bool encoding) {
        MFT_OUTPUT_STREAM_INFO info{};
        check_hresult(codec->GetOutputStreamInfo(0, &info));
        MFT_OUTPUT_DATA_BUFFER data{};
        if (!(info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES))) {
            if (!encoding || info.cbSize > max_frame) throw_hresult(MF_E_INVALIDMEDIATYPE);
            com_ptr<IMFMediaBuffer> b;
            check_hresult(MFCreateAlignedMemoryBuffer(info.cbSize ? info.cbSize : max_frame,
                                                      info.cbAlignment ? info.cbAlignment - 1 : 0, b.put()));
            sample = sample_with(b.get());
            data.pSample = sample.get();
        }
        DWORD flags{};
        auto hr = codec->ProcessOutput(0, 1, &data, &flags);
        if (data.pEvents) data.pEvents->Release();
        if (sample.get() != data.pSample) sample.attach(data.pSample);
        return hr;
    }
};

class Encoder : private Transform {
    struct Candidates {
        IMFActivate** items{};
        UINT32 count{};
        ~Candidates() {
            for (UINT32 i = 0; i < count; ++i) items[i]->Release();
            CoTaskMemFree(items);
        }
    };
    com_ptr<IMFActivate> instance;
    com_ptr<IMFMediaEventGenerator> events;
    com_ptr<ICodecAPI> controls;
    unsigned requests{};
    bool need_sync{true};
    bool sent_sync{};
    std::vector<uint8_t> header;
    unsigned nal_width{};
    bool checked_header{};
    uint32_t last_key{};
    unsigned fps;
    bool first{true};

    void set(REFGUID key, ULONG value) {
        if (!controls) return;
        VARIANT v{};
        v.vt = VT_UI4;
        v.ulVal = value;
        // Optional hardware controls. Keyframe and output validation below
        // also apply to drivers that don't implement these hints.
        controls->SetValue(&key, &v);
    }
    void configure(const Graphics& gpu, Size size) {
        com_ptr<IMFAttributes> attrs;
        check_hresult(codec->GetAttributes(attrs.put()));
        check_hresult(attrs->SetUINT32(MF_TRANSFORM_ASYNC_UNLOCK, TRUE));
        attrs->SetUINT32(MF_LOW_LATENCY, TRUE);
        bind(gpu);
        controls = codec.try_as<ICodecAPI>();
        set(CODECAPI_AVEncMPVGOPSize, fps);
        set(CODECAPI_AVEncMPVDefaultBPictureCount, 0);
        set(CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_CBR);
        auto out = media(MFVideoFormat_H264, size, fps);
        check_hresult(out->SetUINT32(MF_MT_AVG_BITRATE, fps == 15 ? 750000 : size.height == 720 ? 1500000 : 3000000));
        check_hresult(out->SetUINT32(MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base));
        check_hresult(codec->SetOutputType(0, out.get(), 0));
        check_hresult(codec->SetInputType(0, media(MFVideoFormat_NV12,size,fps).get(), 0));
        events = codec.as<IMFMediaEventGenerator>();
        begin();
    }

    void read_header() {
        com_ptr<IMFMediaType> format;
        if (FAILED(codec->GetOutputCurrentType(0, format.put()))) return;
        UINT32 length{};
        const auto hr = format->GetBlobSize(MF_MT_MPEG_SEQUENCE_HEADER, &length);
        // This blob is optional: encoders may send complete keyframes in-band.
        if (FAILED(hr) || length == 0 || length > 65536) return;
        std::vector<uint8_t> bytes(length);
        if (FAILED(format->GetBlob(MF_MT_MPEG_SEQUENCE_HEADER, bytes.data(), length, nullptr))) return;
        if (bytes[0] == 1) {
            auto config = avc_config(bytes);
            if (!config.width) return;
            nal_width = config.width;
            header = std::move(config.header);
        } else {
            header = annex(bytes).valid ? std::move(bytes) : convert(bytes);
        }
        auto fields = annex(header);
        if (!fields.sps || !fields.pps) header.clear();
    }

    void publish(Bytes payload, uint32_t tick) {
        if (payload.size() > max_frame) throw_hresult(MF_E_BUFFERTOOSMALL);
        if (!checked_header) {
            read_header();
            checked_header = true;
        }
        std::vector<uint8_t> data;
        if (nal_width) {
            // Prefer the declared framing: 00 00 01 2c can be a 300-byte
            // NAL length, not a three-byte start code.
            data = convert(payload, nal_width, max_frame);
            if (!data.empty()) payload = data;
            else if (!annex(payload).valid) throw_hresult(MF_E_INVALIDMEDIATYPE);
        } else if (!annex(payload).valid) {
            data = convert(payload, 4, max_frame);
            payload = data;
        }
        auto fields = annex(payload);
        if (!fields.valid) throw_hresult(MF_E_INVALIDMEDIATYPE);
        std::vector<uint8_t> joined;
        if (fields.idr && !fields.sync()) {
            if (header.empty()) read_header();
            if (header.empty()) throw_hresult(MF_E_INVALIDMEDIATYPE);
            if (header.size() > max_frame - payload.size()) throw_hresult(MF_E_BUFFERTOOSMALL);
            joined = header;
            joined.insert(joined.end(), payload.begin(), payload.end());
            payload = joined;
        }
        if (fields.idr) { sent_sync = true; last_key = tick; }
        if (!sent_sync) return;
        if (payload.size() > max_frame) throw_hresult(MF_E_BUFFERTOOSMALL);
        need_sync = pico_video_in(payload.data(), payload.size(), tick) != 0;
    }

    void output() {
        Sample sample;
        auto hr = pull(sample, true);
        if (hr == MF_E_TRANSFORM_NEED_MORE_INPUT) return;
        check_hresult(hr);
        if (!sample) return;
        LONGLONG time{};
        check_hresult(sample->GetSampleTime(&time));
        com_ptr<IMFMediaBuffer> b;
        check_hresult(sample->ConvertToContiguousBuffer(b.put()));
        Locked bytes(b.get());
        if (bytes.size) publish({bytes.data, bytes.size}, uint32_t(time * 9 / 1000));
    }

public:
    Encoder(const Graphics& gpu, Size size, unsigned rate) : fps(rate) {
        Candidates candidates;
        MFT_REGISTER_TYPE_INFO input{MFMediaType_Video, MFVideoFormat_NV12};
        MFT_REGISTER_TYPE_INFO output_type{MFMediaType_Video, MFVideoFormat_H264};
        check_hresult(MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
            &input, &output_type, &candidates.items, &candidates.count));
        HRESULT failure = MF_E_TOPO_CODEC_NOT_FOUND;
        for (UINT32 i = 0; i < candidates.count; ++i) {
            auto item = candidates.items[i];
            try {
                check_hresult(item->ActivateObject(__uuidof(IMFTransform), codec.put_void()));
                configure(gpu, size);
                instance.copy_from(item);
                return;
            } catch (...) {
                failure = winrt::to_hresult();
                item->ShutdownObject();
            }
        }
        throw_hresult(failure);
    }
    ~Encoder() {
        codec->ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
        instance->ShutdownObject();
    }

    bool ready() {
        for (;;) {
            com_ptr<IMFMediaEvent> event;
            auto hr = events->GetEvent(MF_EVENT_FLAG_NO_WAIT, event.put());
            if (hr == MF_E_NO_EVENTS_AVAILABLE) break;
            check_hresult(hr);
            check_hresult(event->GetStatus(&hr));
            check_hresult(hr);
            MediaEventType type{};
            check_hresult(event->GetType(&type));
            if (type == METransformNeedInput) ++requests;
            if (type == METransformHaveOutput) output();
        }
        return requests != 0;
    }

    void send(const Texture& image, LONGLONG time) {
        auto tick = uint32_t(time * 9 / 1000);
        if (first) { first = false; last_key = tick; }
        auto elapsed = tick - last_key;
        if (elapsed >= 270000) throw_hresult(MF_E_INVALIDMEDIATYPE);
        if (need_sync || elapsed >= 90000) set(CODECAPI_AVEncVideoForceKeyFrame, 1);
        com_ptr<IMFMediaBuffer> b;
        check_hresult(MFCreateDXGISurfaceBuffer(__uuidof(ID3D11Texture2D), image.get(),0,FALSE,b.put()));
        DWORD bytes{};
        check_hresult(b.as<IMF2DBuffer>()->GetContiguousLength(&bytes));
        check_hresult(b->SetCurrentLength(bytes));
        push(sample_with(b.get()), time, fps);
        --requests;
    }
};

class Decoder : private Transform {
    bool synced{};
    uint32_t previous{};
    LONGLONG time{};
    Size size;
    void negotiate() {
        for (DWORD index = 0; ; ++index) {
            com_ptr<IMFMediaType> out;
            check_hresult(codec->GetOutputAvailableType(0, index, out.put()));
            GUID subtype{};
            check_hresult(out->GetGUID(MF_MT_SUBTYPE, &subtype));
            if (subtype != MFVideoFormat_NV12) continue;
            check_hresult(MFGetAttributeSize(out.get(), MF_MT_FRAME_SIZE, &size.width, &size.height));
            if (!size.width || !size.height || size.width > 1920 || size.height > 1088)
                throw_hresult(MF_E_INVALIDMEDIATYPE);
            check_hresult(codec->SetOutputType(0, out.get(), 0));
            return;
        }
    }
public:
    explicit Decoder(const Graphics& gpu) {
        codec = winrt::create_instance<IMFTransform>(CLSID_CMSH264DecoderMFT);
        com_ptr<IMFAttributes> attrs;
        check_hresult(codec->GetAttributes(attrs.put()));
        check_hresult(attrs->SetUINT32(CODECAPI_AVDecVideoAcceleration_H264, TRUE));
        check_hresult(attrs->SetUINT32(CODECAPI_AVDecVideoMaxCodedWidth, 1920));
        check_hresult(attrs->SetUINT32(CODECAPI_AVDecVideoMaxCodedHeight, 1088));
        attrs->SetUINT32(MF_LOW_LATENCY, TRUE);
        bind(gpu);
        check_hresult(codec->SetInputType(0, media(MFVideoFormat_H264).get(), 0));
        negotiate();
        begin();
    }
    void decode(Bytes data, uint32_t tick, Graphics& gpu, Viewer& viewer) {
        auto fields = annex(data);
        if (!fields.valid || (!synced && !fields.sync())) return;
        if (synced) time += LONGLONG(uint32_t(tick - previous)) * 1000 / 9;
        synced = true;
        previous = tick;
        com_ptr<IMFMediaBuffer> b;
        check_hresult(MFCreateMemoryBuffer(DWORD(data.size()), b.put()));
        {
            Locked locked(b.get());
            std::memcpy(locked.data, data.data(), data.size());
        }
        check_hresult(b->SetCurrentLength(DWORD(data.size())));
        push(sample_with(b.get()), time);
        for (;;) {
            Sample sample;
            auto hr = pull(sample, false);
            if (hr == MF_E_TRANSFORM_NEED_MORE_INPUT) break;
            if (hr == MF_E_TRANSFORM_STREAM_CHANGE) { negotiate(); continue; }
            check_hresult(hr);
            if (!sample) break;
            viewer.show(gpu, sample.get(), size);
        }
    }
};
}
