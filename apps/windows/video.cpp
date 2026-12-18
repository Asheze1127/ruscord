#include "codec.hpp"
#include <winrt/Windows.Foundation.h>
#include <winrt/Windows.Graphics.h>
#include <winrt/Windows.Graphics.Capture.h>
#include <winrt/Windows.Graphics.DirectX.h>
#include <winrt/Windows.Graphics.DirectX.Direct3D11.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <memory>

namespace pico {
namespace {
namespace cap = winrt::Windows::Graphics::Capture;
namespace dx = winrt::Windows::Graphics::DirectX;
using Clock = std::chrono::steady_clock;
using Frame = cap::Direct3D11CaptureFrame;
using Item = cap::GraphicsCaptureItem;
constexpr auto format = dx::DirectXPixelFormat::B8G8R8A8UIntNormalized;

struct Choices {
    std::vector<Source> list;
    std::vector<wstring>& names;
    static BOOL CALLBACK screen(HMONITOR screen, HDC, LPRECT, LPARAM param) {
        auto& self = *reinterpret_cast<Choices*>(param);
        MONITORINFOEXW monitor{};
        monitor.cbSize = sizeof(monitor);
        if (GetMonitorInfoW(screen, &monitor)) {
            self.names.emplace_back(wstring(L"画面全体   ") + monitor.szDevice);
            self.list.push_back({nullptr,screen,0});
        }
        return TRUE;
    }
    static BOOL CALLBACK window(HWND hwnd, LPARAM param) {
        auto& self = *reinterpret_cast<Choices*>(param);
        DWORD pid{};
        wchar_t title[96]{};
        if (!IsWindowVisible(hwnd) || !GetWindowThreadProcessId(hwnd, &pid) ||
            pid == GetCurrentProcessId() || !GetWindowTextW(hwnd, title, 96)) return TRUE;
        self.names.emplace_back(L"アプリ   " + wstring(title) + L"   [" + std::to_wstring(pid) + L"]");
        self.list.push_back({hwnd,nullptr,pid});
        return TRUE;
    }
};

Item capture_item(Source target) {
    if (!cap::GraphicsCaptureSession::IsSupported()) throw_hresult(E_NOTIMPL);
    auto factory = winrt::get_activation_factory<Item,IGraphicsCaptureItemInterop>();
    Item item{nullptr};
    auto iid = winrt::guid_of<cap::IGraphicsCaptureItem>();
    if (target.window) {
        DWORD pid{};
        GetWindowThreadProcessId(target.window,&pid);
        if (!pid || pid != target.pid || pid == GetCurrentProcessId()) throw_hresult(E_ACCESSDENIED);
        check_hresult(factory->CreateForWindow(target.window, iid, winrt::put_abi(item)));
    } else {
        if (!target.monitor) throw_hresult(E_INVALIDARG);
        check_hresult(factory->CreateForMonitor(target.monitor, iid, winrt::put_abi(item)));
    }
    return item;
}

dx::Direct3D11::IDirect3DDevice direct_device(const Graphics& gpu) {
    winrt::com_ptr<IInspectable> result;
    check_hresult(CreateDirect3D11DeviceFromDXGIDevice(gpu.device.as<IDXGIDevice>().get(),result.put()));
    return result.as<dx::Direct3D11::IDirect3DDevice>();
}

struct Capture {
    Item item;
    dx::Direct3D11::IDirect3DDevice device;
    winrt::Windows::Graphics::SizeInt32 size;
    cap::Direct3D11CaptureFramePool pool;
    cap::GraphicsCaptureSession session;
    std::shared_ptr<std::atomic_bool> closed = std::make_shared<std::atomic_bool>(false);
    winrt::event_token token{};
    Capture(Source target, const Graphics& gpu) :
        item(capture_item(target)), device(direct_device(gpu)), size(item.Size()),
        pool(cap::Direct3D11CaptureFramePool::CreateFreeThreaded(device,format,2,size)),
        session(pool.CreateCaptureSession(item)) {
        token = item.Closed([flag=closed](auto&&, auto&&){ *flag = true; });
        session.StartCapture();
    }
    ~Capture() {
        item.Closed(token);
        try { session.Close(); pool.Close(); }
        catch (...) { OutputDebugStringW(L"Pico Voice capture shutdown failed"); }
    }
    Texture next(Graphics& gpu, Size output) {
        if (*closed) throw_hresult(RO_E_CLOSED);
        auto frame = pool.TryGetNextFrame();
        if (!frame) return {};
        if (auto newer = pool.TryGetNextFrame()) frame = newer;
        auto actual = frame.ContentSize();
        if (actual.Width <= 0 || actual.Height <= 0) return {};
        if (actual.Width != size.Width || actual.Height != size.Height) {
            frame.Close();
            pool.Recreate(device,format,2,actual);
            size = actual;
            return {};
        }
        using Access = ::Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess;
        Texture texture;
        check_hresult(frame.Surface().as<Access>()->GetInterface(__uuidof(ID3D11Texture2D),
                                                                  texture.put_void()));
        auto image = gpu.nv12(output);
        gpu.blit(texture,{unsigned(size.Width),unsigned(size.Height)},0,image);
        return image;
    }
};

void capture(std::stop_token end, Source source, unsigned height, Graphics& gpu, const std::atomic<unsigned>& poor) {
    Size dim = height == 1080 ? Size{1920,1080} : Size{1280,720};
    auto codec = std::make_unique<Encoder>(gpu,dim,30);
    auto interval = 33333us;
    Capture screen(source,gpu);
    const auto start = Clock::now();
    auto next = start;
    while (!end.stop_requested()) {
        auto now = Clock::now();
        if (poor.load() >= 2 && interval == 33333us) {
            codec.reset();
            dim = {1280,720};
            interval = 66667us;
            codec = std::make_unique<Encoder>(gpu,dim,15);
        }
        if (codec->ready() && now >= next) {
            auto frame = screen.next(gpu,dim);
            if (frame) {
                codec->send(frame,std::chrono::duration_cast<std::chrono::nanoseconds>(now-start).count()/100);
                next = std::max(next + interval,now);
            }
        }
        std::this_thread::sleep_for(4ms);
    }
}

void watch(std::stop_token end, Graphics& gpu) {
    Viewer viewer(gpu);
    Decoder decoder(gpu);
    std::vector<uint8_t> frame(max_frame);
    while (!end.stop_requested()) {
        if (!viewer.open()) throw_hresult(RO_E_CLOSED);
        uint32_t tick{};
        auto size = pico_video_out(frame.data(),frame.size(),&tick);
        if (size && size <= frame.size()) decoder.decode({frame.data(),size},tick,gpu,viewer);
        else MsgWaitForMultipleObjects(0,nullptr,FALSE,8,QS_ALLINPUT);
    }
}

struct Foundation {
    Foundation() { check_hresult(MFStartup(MF_VERSION,MFSTARTUP_LITE)); }
    ~Foundation() { MFShutdown(); }
};
}

std::vector<Source> sources(std::vector<wstring>& titles) {
    Choices targets{{},titles};
    EnumDisplayMonitors(nullptr,nullptr,Choices::screen,reinterpret_cast<LPARAM>(&targets));
    EnumWindows(Choices::window,reinterpret_cast<LPARAM>(&targets));
    return targets.list;
}

void Video::start(Mode mode, Source selected, unsigned height) {
    stop();
    active = mode;
    thread = std::jthread([this,mode,selected,height](std::stop_token end) {
        try {
            Apartment apartment;
            Foundation mf;
            Graphics gpu;
            if (mode == Watch) watch(end,gpu);
            else capture(end,selected,height,gpu,poor);
        } catch (...) { status = winrt::to_hresult(); }
    });
}
}
