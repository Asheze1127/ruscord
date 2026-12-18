#pragma once
#include "platform.hpp"
#include <d3d11_4.h>
#include <dxgi1_2.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mferror.h>
#include <mftransform.h>

namespace pico {
using Texture = com_ptr<ID3D11Texture2D>;
struct Graphics {
    com_ptr<ID3D11Device> device;
    com_ptr<ID3D11DeviceContext> context;
    com_ptr<IMFDXGIDeviceManager> manager;
    com_ptr<ID3D11VideoProcessorEnumerator> formats;
    com_ptr<ID3D11VideoProcessor> processor;
    Size prev_in, prev_out;

    Graphics() {
        check_hresult(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr,
            D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            nullptr, 0, D3D11_SDK_VERSION, device.put(), nullptr, context.put()));
        context.as<ID3D11Multithread>()->SetMultithreadProtected(TRUE);
        UINT token{};
        check_hresult(MFCreateDXGIDeviceManager(&token, manager.put()));
        check_hresult(manager->ResetDevice(device.get(), token));
    }

    Texture nv12(Size dim) {
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = dim.width;
        desc.Height = dim.height;
        desc.MipLevels = desc.ArraySize = desc.SampleDesc.Count = 1;
        desc.Format = DXGI_FORMAT_NV12;
        desc.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_VIDEO_ENCODER;
        Texture surface;
        check_hresult(device->CreateTexture2D(&desc, nullptr, surface.put()));
        return surface;
    }

    void configure(Size input, Size output) {
        if (input == prev_in && output == prev_out) return;
        D3D11_VIDEO_PROCESSOR_CONTENT_DESC desc{};
        desc.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
        desc.InputFrameRate = desc.OutputFrameRate = {30,1};
        desc.InputWidth = input.width;
        desc.InputHeight = input.height;
        desc.OutputWidth = output.width;
        desc.OutputHeight = output.height;
        desc.Usage = D3D11_VIDEO_USAGE_PLAYBACK_NORMAL;
        auto gpu = device.as<ID3D11VideoDevice>();
        check_hresult(gpu->CreateVideoProcessorEnumerator(&desc, formats.put()));
        check_hresult(gpu->CreateVideoProcessor(formats.get(), 0, processor.put()));
        auto video = context.as<ID3D11VideoContext>();
        RECT src{0,0,LONG(input.width),LONG(input.height)};
        auto box = fit(input, output);
        RECT dst{box.x,box.y,box.right,box.bottom};
        video->VideoProcessorSetStreamSourceRect(processor.get(), 0, TRUE, &src);
        video->VideoProcessorSetStreamDestRect(processor.get(), 0, TRUE, &dst);
        video->VideoProcessorSetStreamFrameFormat(processor.get(),0,D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
        D3D11_VIDEO_COLOR clear{};
        clear.RGBA.A = 1;
        video->VideoProcessorSetOutputBackgroundColor(processor.get(), FALSE, &clear);
        prev_in = input;
        prev_out = output;
    }

    void blit(const Texture& input, Size region, UINT slice, const Texture& output) {
        D3D11_TEXTURE2D_DESC desc{};
        output->GetDesc(&desc);
        configure(region, {desc.Width, desc.Height});
        auto gpu = device.as<ID3D11VideoDevice>();
        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC source{};
        source.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
        source.Texture2D.ArraySlice = slice;
        com_ptr<ID3D11VideoProcessorInputView> in;
        check_hresult(gpu->CreateVideoProcessorInputView(input.get(), formats.get(), &source, in.put()));
        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC dest{};
        dest.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
        com_ptr<ID3D11VideoProcessorOutputView> out;
        check_hresult(gpu->CreateVideoProcessorOutputView(output.get(), formats.get(), &dest, out.put()));
        D3D11_VIDEO_PROCESSOR_STREAM stream{};
        stream.Enable = TRUE;
        stream.pInputSurface = in.get();
        check_hresult(context.as<ID3D11VideoContext>()->VideoProcessorBlt(
            processor.get(), out.get(), 0, 1, &stream));
    }
};

// Keep DXGI and HWND messages on one thread. The main window can stop this worker
// without a cross-thread Present / SendMessage deadlock.
class Viewer {
    HWND window{};
    com_ptr<IDXGISwapChain1> chain;
    Size size;

    static LRESULT CALLBACK procedure(HWND hwnd, UINT msg, WPARAM w, LPARAM l) {
        if (msg == WM_CLOSE) { ShowWindow(hwnd,SW_HIDE); return 0; }
        if (msg == WM_ERASEBKGND) return 1;
        return DefWindowProcW(hwnd,msg,w,l);
    }
public:
    explicit Viewer(const Graphics& gpu) {
        WNDCLASSW wc{};
        wc.lpfnWndProc = procedure;
        wc.hInstance = GetModuleHandleW(nullptr);
        wc.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wc.lpszClassName = L"PicoPlayer";
        if (!RegisterClassW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS)
            winrt::throw_last_error();
        window = CreateWindowW(wc.lpszClassName, L"Pico Voice    |    画面共有   ・   閉じると視聴終了",
            WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CW_USEDEFAULT, 960, 580,
            nullptr, nullptr, wc.hInstance, nullptr);
        if (!window) winrt::throw_last_error();
        try {
            create_swapchain(gpu);
            ShowWindow(window,SW_SHOW);
        } catch (...) { DestroyWindow(window); throw; }
    }
    void create_swapchain(const Graphics& gpu) {
        com_ptr<IDXGIAdapter> adapter;
        check_hresult(gpu.device.as<IDXGIDevice>()->GetAdapter(adapter.put()));
        com_ptr<IDXGIFactory2> factory;
        check_hresult(adapter->GetParent(__uuidof(IDXGIFactory2), factory.put_void()));
        DXGI_SWAP_CHAIN_DESC1 desc{};
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.SampleDesc.Count = 1;
        desc.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        desc.BufferCount = 2;
        desc.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
        check_hresult(factory->CreateSwapChainForHwnd(gpu.device.get(), window, &desc,
                                                       nullptr, nullptr, chain.put()));
    }
    ~Viewer() {
        chain = nullptr;
        DestroyWindow(window);
    }
    bool open() {
        MSG msg{};
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        return IsWindowVisible(window) != FALSE;
    }
    void show(Graphics& gpu, IMFSample* sample, Size content) {
        if (IsIconic(window)) return;
        RECT rect{};
        GetClientRect(window,&rect);
        Size next{unsigned(rect.right),unsigned(rect.bottom)};
        if (!next.width || !next.height) return;
        if (size != next) {
            check_hresult(chain->ResizeBuffers(0, next.width, next.height, DXGI_FORMAT_UNKNOWN, 0));
            size = next;
        }
        com_ptr<IMFMediaBuffer> buffer;
        check_hresult(sample->GetBufferByIndex(0, buffer.put()));
        auto surface = buffer.as<IMFDXGIBuffer>();
        Texture input, output;
        UINT slice{};
        check_hresult(surface->GetResource(__uuidof(ID3D11Texture2D), input.put_void()));
        check_hresult(surface->GetSubresourceIndex(&slice));
        check_hresult(chain->GetBuffer(0, __uuidof(ID3D11Texture2D), output.put_void()));
        gpu.blit(input, content, slice, output);
        check_hresult(chain->Present(0, 0));
    }
};
}
