#pragma once
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <unknwn.h>
#include <winrt/base.h>
#include <atomic>
#include <string>
#include <thread>
#include <vector>
#include "../../include/pico.h"
#include "policy.hpp"

namespace pico {
using winrt::check_hresult;
using winrt::com_ptr;
using winrt::throw_hresult;
using std::wstring;
using namespace std::chrono_literals;
struct Apartment {
    Apartment() { winrt::init_apartment(winrt::apartment_type::multi_threaded); }
    ~Apartment() { winrt::uninit_apartment(); }
};
struct Device {
    wstring label, id;
};
std::vector<Device> devices(bool capture);
enum class Sound { Mic, Speakers, Game };
struct Endpoint {
    std::atomic<HRESULT> status{S_OK};
    std::jthread thread;
    void start(Sound direction, wstring id, DWORD pid = 0);
    void stop() { thread = {}; status = S_OK; }
};

struct Source {
    HWND window{};
    HMONITOR monitor{};
    DWORD pid{};
};
std::vector<Source> sources(std::vector<wstring>& titles);
struct Video {
    enum Mode { Off, Share, Watch };
    std::atomic<HRESULT> status{S_OK};
    Mode active{Off};
    std::atomic<unsigned> poor{};
    std::jthread thread;
    void start(Mode mode, Source selected, unsigned height);
    void stop() { thread = {}; active = Off; status = S_OK; poor = 0; }
};
}
