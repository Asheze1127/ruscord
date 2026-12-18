#pragma once

#include <cstdint>
#include <cstddef>
#include <limits>
#include <span>
#include <vector>

namespace pico {
// One sample per second. Two poor samples reduce only the share, preserving VC.
// Stay there until a new share instead of repeatedly reconfiguring the codec.
constexpr unsigned adapt(unsigned previous, double loss, double rtt) {
    if (previous >= 2) return 2;
    return (loss >= 2 || rtt >= 150) ? previous + 1 : 0;
}

struct Parent { uint32_t id, launcher; };
// A process-tree loopback of our launcher would include the voice client.
constexpr bool independent(uint32_t client, uint32_t target, std::span<const Parent> tasks) {
    bool active = false;
    for (const auto& p : tasks) if (p.id == target) active = true;
    if (!client || !target || !active) return false;
    for (size_t i=0; i<tasks.size(); ++i) {
        if (client == target) return false;
        uint32_t launcher{};
        bool known = false;
        for (const auto& p : tasks) {
            if (p.id != client) continue;
            known = true;
            launcher = p.launcher;
            break;
        }
        if (!launcher) return known || i != 0;
        client = launcher;
    }
    return false;
}
struct Consent {
    uint32_t chosen_pid, current_pid, client_pid;
    bool process_audio;
    constexpr bool allowed() const {
        return chosen_pid == current_pid && chosen_pid != client_pid &&
               (chosen_pid || !process_audio);
    }
};

struct Size {
    unsigned width{}, height{};
    constexpr bool operator==(const Size&) const = default;
};
struct Box {
    int x{}, y{}, right{}, bottom{};
    constexpr bool operator==(const Box&) const = default;
};

// Preserve the entire source. NV12 chroma requires even dimensions and offsets.
constexpr Box fit(Size src, Size dst) {
    if (!src.width || !src.height || !dst.width || !dst.height) return {};
    const bool wide = uint64_t(src.width) * dst.height >= uint64_t(src.height) * dst.width;
    int w = int(wide ? dst.width : uint64_t(dst.height) * src.width / src.height) & ~1;
    int h = int(wide ? uint64_t(dst.width) * src.height / src.width : dst.height) & ~1;
    int x = (int(dst.width) - w) / 2 & ~1;
    int y = (int(dst.height) - h) / 2 & ~1;
    return {x,y,x+w,y+h};
}

inline void downmix(const int16_t* stereo, std::span<float> mono) {
    for (auto& sample : mono) {
        sample = (int(stereo[0]) + int(stereo[1])) / 65536.f;
        stereo += 2;
    }
}

struct Nals {
    bool valid{}, sps{}, pps{}, idr{};
    bool sync() const { return sps && pps && idr; }
};
using Bytes = std::span<const uint8_t>;

inline Nals annex(Bytes bytes) {
    size_t zeros{};
    Nals found;
    for (size_t i = 0; i < bytes.size(); ++i) {
        if (!bytes[i]) { ++zeros; continue; }
        if (zeros >= 2 && bytes[i] == 1 && i+1 < bytes.size()) {
            found.valid = true;
            auto type = bytes[++i] & 31;
            found.sps |= type == 7;
            found.pps |= type == 8;
            found.idr |= type == 5;
        }
        if (!found.valid) return {};
        zeros = 0;
    }
    return found;
}

// Some encoder MFTs deliver AVC samples rather than Annex B. avcC declares
// the sample length-field size separately from its 16-bit SPS/PPS lengths.
inline std::vector<uint8_t> convert(Bytes input, unsigned width = 4,
                                    size_t limit = std::numeric_limits<size_t>::max()) {
    if ((width != 1 && width != 2 && width != 4) || input.size() > limit) return {};
    std::vector<uint8_t> out;
    out.reserve(input.size());
    while (!input.empty()) {
        if (input.size() < width) return {};
        size_t n = 0;
        for (auto b : input.first(width)) n = (n << 8) | b;
        input = input.subspan(width);
        if (!n || n > input.size() || (input[0] & 0x80) || !(input[0] & 31) ||
            limit - out.size() < 4 || n > limit - out.size() - 4) return {};
        out.insert(out.end(), {0,0,0,1});
        out.insert(out.end(), input.begin(), input.begin() + n);
        input = input.subspan(n);
    }
    return out;
}

struct AvcConfig {
    unsigned width{};
    std::vector<uint8_t> header;
};

// The sender negotiates Baseline H.264. Require both parameter sets. Never
// interpret a malformed configuration record as a usable keyframe header.
inline AvcConfig avc_config(Bytes in) {
    if (in.size() < 7 || in.size() > 65536 || in[0] != 1 ||
        (in[4] & 0xfc) != 0xfc || (in[5] & 0xe0) != 0xe0) return {};
    AvcConfig result{unsigned(1 + (in[4] & 3)), {}};
    if (result.width == 3) return {};
    unsigned count = in[5] & 31;
    in = in.subspan(6);
    for (unsigned type : {7u,8u}) {
        if (!count) return {};
        for (unsigned i = 0; i < count; ++i) {
            if (in.size() < 3) return {};
            const size_t n = (size_t(in[0]) << 8) | in[1];
            in = in.subspan(2);
            if (!n || n > in.size() || (in[0] & 0x80) || (in[0] & 31) != type) return {};
            result.header.insert(result.header.end(), {0,0,0,1});
            result.header.insert(result.header.end(), in.begin(), in.begin() + n);
            in = in.subspan(n);
        }
        if (type == 7) {
            if (in.empty()) return {};
            count = in[0];
            in = in.subspan(1);
        }
    }
    return in.empty() ? result : AvcConfig{};
}
}
