#include "platform.hpp"
#include <mmreg.h>
#include <tlhelp32.h>
#include <audioclient.h>
#include <mmdeviceapi.h>
#include <audioclientactivationparams.h>
#include <initguid.h>
#include <functiondiscoverykeys_devpkey.h>
#include <algorithm>
#include <array>

namespace pico {
namespace {
auto enumerator() {
    return winrt::create_instance<IMMDeviceEnumerator>(__uuidof(MMDeviceEnumerator));
}

Device describe(IMMDevice* device) {
    com_ptr<IPropertyStore> properties;
    check_hresult(device->OpenPropertyStore(STGM_READ, properties.put()));
    PROPVARIANT prop{};
    check_hresult(properties->GetValue(PKEY_Device_FriendlyName, &prop));
    wstring label = prop.vt == VT_LPWSTR ? prop.pwszVal : L"音声デバイス";
    PropVariantClear(&prop);
    wchar_t* id{};
    check_hresult(device->GetId(&id));
    Device result{label, id};
    CoTaskMemFree(id);
    return result;
}

com_ptr<IAudioClient> activate(const wstring& id, bool input) {
    com_ptr<IMMDevice> device;
    if (id.empty())
        check_hresult(enumerator()->GetDefaultAudioEndpoint(input ? eCapture : eRender,
                                                           eCommunications, device.put()));
    else
        check_hresult(enumerator()->GetDevice(id.c_str(), device.put()));
    com_ptr<IAudioClient> client;
    check_hresult(device->Activate(__uuidof(IAudioClient), CLSCTX_ALL, nullptr, client.put_void()));
    return client;
}

// The OS owns a reference while activation is outstanding. Never retain a pointer
// into the UI or audio worker stack in this completion object.
struct Activation : winrt::implements<Activation, IActivateAudioInterfaceCompletionHandler> {
    winrt::handle done{CreateEventW(nullptr, FALSE, FALSE, nullptr)};
    com_ptr<IUnknown> result;
    HRESULT status{E_PENDING};
    HRESULT __stdcall ActivateCompleted(IActivateAudioInterfaceAsyncOperation* op) noexcept override {
        HRESULT hr = op->GetActivateResult(&status, result.put());
        if (FAILED(hr)) status = hr;
        SetEvent(done.get());
        return S_OK;
    }
};

com_ptr<IAudioClient> loopback(DWORD pid) {
    winrt::file_handle snapshot{CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0)};
    if (!snapshot) winrt::throw_last_error();
    PROCESSENTRY32W entry{};
    entry.dwSize = sizeof(entry);
    std::vector<Parent> parents;
    winrt::check_bool(Process32FirstW(snapshot.get(),&entry));
    do {
        parents.push_back({entry.th32ProcessID,entry.th32ParentProcessID});
    } while (Process32NextW(snapshot.get(),&entry));
    if (GetLastError()!=ERROR_NO_MORE_FILES) winrt::throw_last_error();
    if (!independent(GetCurrentProcessId(),pid,parents)) throw_hresult(E_ACCESSDENIED);
    auto completion = winrt::make_self<Activation>();
    AUDIOCLIENT_ACTIVATION_PARAMS params{};
    params.ActivationType = AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK;
    params.ProcessLoopbackParams.TargetProcessId = pid;
    params.ProcessLoopbackParams.ProcessLoopbackMode = PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE;
    PROPVARIANT prop{};
    prop.vt = VT_BLOB;
    prop.blob = {sizeof(params), reinterpret_cast<BYTE*>(&params)};
    com_ptr<IActivateAudioInterfaceAsyncOperation> op;
    check_hresult(ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
        __uuidof(IAudioClient), &prop, completion.get(), op.put()));
    if (WaitForSingleObject(completion->done.get(), 3000) != WAIT_OBJECT_0)
        throw_hresult(HRESULT_FROM_WIN32(ERROR_TIMEOUT));
    check_hresult(completion->status);
    if (!completion->result) throw_hresult(E_NOINTERFACE);
    return completion->result.as<IAudioClient>();
}

struct Stream {
    winrt::handle ready{CreateEventW(nullptr, FALSE, FALSE, nullptr)};
    com_ptr<IAudioClient> client;
    com_ptr<IAudioCaptureClient> reader;
    com_ptr<IAudioRenderClient> writer;
    UINT32 capacity{};
    std::array<float, 8192> mono{};

    Stream(Sound direction, const wstring& id, DWORD pid) {
        const bool game = direction == Sound::Game;
        const bool input = direction != Sound::Speakers;
        client = game ? loopback(pid) : activate(id, input);
        DWORD flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM;
        if (game) flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
        else flags |= AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        WAVEFORMATEX format{WAVE_FORMAT_IEEE_FLOAT, 1, 48000, 192000, 4, 32, 0};
        if (game) format = {WAVE_FORMAT_PCM, 2, 48000, 192000, 4, 16, 0};
        check_hresult(client->Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 300000, 0, &format, nullptr));
        check_hresult(client->SetEventHandle(ready.get()));
        if (input)
            check_hresult(client->GetService(__uuidof(IAudioCaptureClient), reader.put_void()));
        else {
            check_hresult(client->GetService(__uuidof(IAudioRenderClient), writer.put_void()));
            check_hresult(client->GetBufferSize(&capacity));
        }
        check_hresult(client->Start());
    }
    ~Stream() { client->Stop(); }

    void capture(bool game) {
        UINT32 n{};
        DWORD flags{};
        BYTE* data{};
        for (;;) {
            auto hr = reader->GetBuffer(&data, &n, &flags, nullptr, nullptr);
            if (hr == AUDCLNT_S_BUFFER_EMPTY) break;
            check_hresult(hr);
            for (UINT32 pos = 0; pos < n;) {
                const auto count = std::min<UINT32>(static_cast<UINT32>(mono.size()), n - pos);
                const float* samples = mono.data();
                if (flags & AUDCLNT_BUFFERFLAGS_SILENT) std::fill_n(mono.data(), count, 0.f);
                else if (game) downmix(reinterpret_cast<int16_t*>(data) + 2 * pos, {mono.data(), count});
                else samples = reinterpret_cast<float*>(data) + pos;
                if (game) pico_game_audio(samples, count);
                else pico_input(samples, count);
                pos += count;
            }
            check_hresult(reader->ReleaseBuffer(n));
        }
    }

    void render() {
        UINT32 used{};
        check_hresult(client->GetCurrentPadding(&used));
        if (used >= capacity) return;
        UINT32 count = std::min<UINT32>(8192, capacity - used);
        BYTE* data{};
        check_hresult(writer->GetBuffer(count, &data));
        pico_output(reinterpret_cast<float*>(data), count);
        check_hresult(writer->ReleaseBuffer(count, 0));
    }
};
}

std::vector<Device> devices(bool capture) {
    std::vector<Device> choices{{L"既定の通信デバイス", L""}};
    com_ptr<IMMDeviceCollection> endpoints;
    check_hresult(enumerator()->EnumAudioEndpoints(capture ? eCapture : eRender,
                                                   DEVICE_STATE_ACTIVE, endpoints.put()));
    UINT count{};
    check_hresult(endpoints->GetCount(&count));
    for (UINT index = 0; index < count; ++index) {
        com_ptr<IMMDevice> device;
        check_hresult(endpoints->Item(index, device.put()));
        choices.push_back(describe(device.get()));
    }
    return choices;
}

void Endpoint::start(Sound direction, wstring id, DWORD pid) {
    stop();
    thread = std::jthread([this, direction, id, pid](std::stop_token end) {
        try {
            Apartment apartment;
            Stream stream(direction, id, pid);
            winrt::handle wake{CreateEventW(nullptr, TRUE, FALSE, nullptr)};
            std::stop_callback on_stop(end, [&]{ SetEvent(wake.get()); });
            HANDLE events[]{wake.get(), stream.ready.get()};
            while (!end.stop_requested()) {
                DWORD result = WaitForMultipleObjects(2, events, FALSE, 1500);
                if (result == WAIT_OBJECT_0) return;
                if (result == WAIT_TIMEOUT && direction == Sound::Game) continue;
                if (result != WAIT_OBJECT_0 + 1) throw_hresult(AUDCLNT_E_DEVICE_INVALIDATED);
                if (direction == Sound::Speakers) stream.render();
                else stream.capture(direction == Sound::Game);
            }
        } catch (...) { status = winrt::to_hresult(); }
    });
}
}
