#include "../policy.hpp"
#include <cassert>
#include <cmath>
using namespace pico;

int main() {
    assert((adapt(0,0.1,50)==0));
    assert((adapt(1,5.,15)==2));
    assert((adapt(1,1.,150)==2));
    assert((adapt(1,1.,20)==0));
    assert((adapt(2,0.,10)==2)); // stay reduced until next share
    constexpr Parent parents[]{{11,22},{22,33},{33,44},{44,0},{50,22}};
    assert((independent(11,50,parents)));
    assert((!independent(11,22,parents)));
    assert((!independent(11,44,parents)));
    assert((!independent(11,11,parents)));
    assert((!independent(11,50,{})));
    constexpr Parent loop[]{{11,22},{22,11},{50,22}};
    assert((!independent(11,50,loop)));
    constexpr Consent window{41, 41, 17, true};
    assert((window.allowed()));
    assert((!Consent{41, 42, 17, true}.allowed())); // window reused
    assert((!Consent{41, 41, 41, true}.allowed())); // no VC loopback
    assert((!Consent{0, 0, 17, true}.allowed())); // monitor + audio
    assert((Consent{0, 0, 17, false}.allowed()));
    assert((!Consent{41, 0, 17, false}.allowed()));
    assert((fit({1920,1080},{1280,720}) == Box{0,0,1280,720}));
    assert((fit({1600,1200},{1280,720}) == Box{160,0,1120,720}));
    assert((fit({1280,720},{800,600}) == Box{0,74,800,524}));
    assert((fit({1280,0},{1280,720}) == Box{}));
    assert((fit({0,720},{1280,720}) == Box{}));
    assert((fit({1280,720},{0,720}) == Box{}));
    constexpr unsigned char data[]{0,0,1,0x67,8,0,0,0,1,0x68,0,0,1,0x65,0};
    assert(annex(data).sync());
    assert(!annex(std::span(data).first(9)).sync());
    assert(!annex({}).valid);
    constexpr unsigned char avcc[]{0,0,0,2,0x65,10};
    assert(!annex(avcc).valid);
    assert(!annex(std::span(data).last(4)).valid);
    constexpr unsigned char sizes[]{0,0,0,2,0x67,8,0,0,0,1,0x68,0,0,0,2,0x65,0};
    auto converted=convert(sizes);
    assert(annex(converted).sync());
    assert(convert(std::span(sizes).first(11)).size()==11);
    assert(convert(std::span(sizes).first(12)).empty());
    assert(convert(std::span(sizes).first(16)).empty());
    constexpr unsigned char overflow[]{255,255,255,255,1};
    assert(convert(overflow).empty());
    // Baseline AVCDecoderConfigurationRecord with one SPS, one PPS and
    // two-byte sample lengths, unlike the two-byte parameter-set lengths.
    constexpr unsigned char cfg[]{1,66,0,31,0xfd,0xe1,0,3,0x67,66,31,1,0,2,0x68,0xce};
    auto cfg2 = avc_config(cfg);
    assert(cfg2.width == 2);
    assert(annex(cfg2.header).sps && annex(cfg2.header).pps);
    constexpr unsigned char sample2[]{0,2,0x65,7};
    auto key = convert(sample2,cfg2.width);
    auto full = cfg2.header;
    full.insert(full.end(),key.begin(),key.end());
    assert(annex(full).sync());
    for (size_t n=0; n<sizeof(cfg); ++n) assert(!avc_config(std::span(cfg).first(n)).width);
    auto cfgcopy = std::vector<uint8_t>(std::begin(cfg),std::end(cfg));
    cfgcopy[4] = 0xff;
    assert(avc_config(cfgcopy).width == 4);
    cfgcopy[4] = 0xfc;
    assert(avc_config(cfgcopy).width == 1);
    cfgcopy[4] = 0xfe; // reserved three-byte length
    assert(!avc_config(cfgcopy).width);
    cfgcopy[4] = 0xff;
    cfgcopy.back() = 0; cfgcopy[cfgcopy.size()-2] = 0x67;
    assert(!avc_config(cfgcopy).width); // PPS must contain a PPS NAL
    constexpr unsigned char sample1[]{1,0x67,1,0x68,1,0x65};
    assert(annex(convert(sample1,1,15)).sync());
    assert(convert(sample1,1,14).empty()); // start-code expansion is bounded
    assert(convert(sample1,3).empty());
    constexpr unsigned char invalid_nal[]{0,1,0x80};
    assert(convert(invalid_nal,2).empty());
    std::vector<uint8_t> ambiguous(304,0x55);
    ambiguous[0]=0; ambiguous[1]=0; ambiguous[2]=1; ambiguous[3]=44;
    ambiguous[4]=0x65; // big-endian 300 imitates a three-byte start code
    assert(!annex(ambiguous).idr && annex(convert(ambiguous,4)).idr);
    const int16_t samples[]{32767,32767,3200,-3200,-32768,-32768};
    float dest[3];
    downmix(samples,dest);
    assert(dest[0] == 32767.f / 32768.f && dest[1] == 0 && dest[2] == -1);
}
