//! Bindings for the 64-bit v0.25.0 C ABI (include/rtc/rtc.h).
//! Build against this exact version. All enums in this ABI are C ints.
use std::ffi::{c_char, c_void};

type Str = *const c_char;
pub type Token = *mut c_void;
type Pair = extern "C" fn(i32, i32, Token);
type Msg = unsafe extern "C" fn(i32, Str, i32, Token);
type Video = unsafe extern "C" fn(i32, Str, i32, *const FrameInfo, Token);

#[derive(Default)]
#[repr(C)]
pub struct Config {
    pub servers: *const Str,
    pub count: i32,
    pub proxy: Str,
    pub bind: Str,
    pub cert_type: i32,
    pub cert: Str,
    pub key: Str,
    pub pass: Str,
    pub policy: i32,
    pub ice_tcp: bool,
    pub ice_mux: bool,
    pub manual_sdp: bool,
    pub force_media: bool,
    pub port_start: u16,
    pub port_end: u16,
    pub mtu: i32,
    pub data_size: i32,
    pub disable_fingerprint_verification: bool,
}

#[repr(C)]
pub struct Media {
    pub direction: i32,
    pub codec: i32,
    pub pt: i32,
    pub ssrc: u32,
    pub mid: Str,
    pub name: Str,
    pub msid: Str,
    pub track_id: Str,
    pub profile: Str,
}

#[derive(Default)]
#[repr(C)]
pub struct Packetizer {
    pub ssrc: u32,
    pub cname: Str,
    pub pt: u8,
    pub clock: u32,
    pub seq: u16,
    pub tick: u32,
    pub max_fragment: u16,
    pub nal_separator: i32,
    pub obu: i32,
    pub playout: u8,
    pub playout_min: u16,
    pub playout_max: u16,
    pub color: [u8; 7],
}

#[repr(C)]
pub struct FrameInfo {
    pub tick: u32,
    pub pt: u8,
    pub seconds: f64,
}

const _: () = {
    assert!(size_of::<Config>() == 88);
    assert!(std::mem::offset_of!(Config, disable_fingerprint_verification) == 84);
    assert!(size_of::<Media>() == 56);
    assert!(size_of::<Packetizer>() == 64);
    assert!(std::mem::offset_of!(Packetizer, nal_separator) == 36);
    assert!(size_of::<FrameInfo>() == 16);
};

unsafe extern "C" {
    pub fn rtcInitLogger(level: i32, cb: Option<extern "C" fn(i32, Str)>);
    pub fn rtcSetThreadPoolSize(size: u32) -> i32;
    pub fn rtcCreatePeerConnection(config: *const Config) -> i32;
    pub fn rtcSetUserPointer(id: i32, token: Token);
    pub fn rtcSetStateChangeCallback(pc: i32, cb: Pair) -> i32;
    pub fn rtcSetGatheringStateChangeCallback(pc: i32, cb: Pair) -> i32;
    pub fn rtcSetTrackCallback(pc: i32, cb: Pair) -> i32;
    pub fn rtcSetLocalDescription(pc: i32, kind: Str) -> i32;
    pub fn rtcGetLocalDescription(pc: i32, buffer: *mut c_char, size: i32) -> i32;
    pub fn rtcSetRemoteDescription(pc: i32, sdp: Str, kind: Str) -> i32;
    pub fn rtcDeletePeerConnection(pc: i32) -> i32;
    pub fn rtcAddTrackEx(pc: i32, media: *const Media) -> i32;
    pub fn rtcGetTrackMid(id: i32, buffer: *mut c_char, size: i32) -> i32;
    pub fn rtcSetOpusPacketizer(id: i32, packetizer: *const Packetizer) -> i32;
    pub fn rtcSetH264Packetizer(id: i32, packetizer: *const Packetizer) -> i32;
    pub fn rtcSetH264Depacketizer(id: i32, separator: i32) -> i32;
    pub fn rtcChainRtcpReceivingSession(id: i32) -> i32;
    pub fn rtcChainRtcpSrReporter(id: i32) -> i32;
    pub fn rtcChainRtcpNackResponder(id: i32, packets: u32) -> i32;
    pub fn rtcChainPliHandler(id: i32, cb: extern "C" fn(i32, Token)) -> i32;
    pub fn rtcSetFrameCallback(id: i32, cb: Video) -> i32;
    pub fn rtcSetMessageCallback(id: i32, cb: Msg) -> i32;
    pub fn rtcSetTrackRtpTimestamp(id: i32, timestamp: u32) -> i32;
    pub fn rtcSendMessage(id: i32, data: Str, size: i32) -> i32;
    pub fn rtcRequestKeyframe(id: i32) -> i32;
    pub fn rtcIsOpen(id: i32) -> bool;
    pub fn rtcDeleteTrack(id: i32) -> i32;
    pub fn rtcCleanup();
}
