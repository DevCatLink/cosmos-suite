//! Hand-written bindings for the parts of moonlight-common-c (Limelight.h) and libopus that
//! Cosmos Play uses. Layouts mirror the C structs exactly (checked against the vendored header).
#![allow(non_snake_case, non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_int, c_uint, c_void};

pub const STREAM_CFG_AUTO: c_int = 2;
pub const COLORSPACE_REC_601: c_int = 0;
pub const COLORSPACE_REC_709: c_int = 1;
pub const COLORSPACE_REC_2020: c_int = 2;
pub const COLOR_RANGE_LIMITED: c_int = 0;
pub const COLOR_RANGE_FULL: c_int = 1;
pub const ENCFLG_AUDIO: c_int = 1;

pub const BUFFER_TYPE_PICDATA: c_int = 0;
pub const FRAME_TYPE_IDR: c_int = 1;

pub const fn audio_cfg(channels: c_int, mask: c_int) -> c_int { (mask << 16) | (channels << 8) | 0xCA }
pub const AUDIO_CONFIGURATION_STEREO: c_int = audio_cfg(2, 0x3);
pub const AUDIO_CONFIGURATION_51_SURROUND: c_int = audio_cfg(6, 0x3F);

pub const VIDEO_FORMAT_H264: c_int = 0x0001;
pub const VIDEO_FORMAT_H265: c_int = 0x0100;
pub const VIDEO_FORMAT_H265_MAIN10: c_int = 0x0200;
pub const VIDEO_FORMAT_MASK_H264: c_int = 0x000F;
pub const VIDEO_FORMAT_MASK_H265: c_int = 0x0F00;
pub const VIDEO_FORMAT_MASK_10BIT: c_int = 0xAA00;
pub const VIDEO_FORMAT_AV1_MAIN8: c_int = 0x1000;
pub const VIDEO_FORMAT_AV1_MAIN10: c_int = 0x2000;
pub const VIDEO_FORMAT_MASK_AV1: c_int = 0xF000;

pub const CAPABILITY_REFERENCE_FRAME_INVALIDATION_AVC: c_int = 0x2;
pub const CAPABILITY_REFERENCE_FRAME_INVALIDATION_HEVC: c_int = 0x4;

pub const DR_OK: c_int = 0;
pub const DR_NEED_IDR: c_int = -1;

pub const STAGE_MAX: c_int = 12;
pub const ML_ERROR_GRACEFUL_TERMINATION: c_int = 0;
pub const ML_ERROR_NO_VIDEO_TRAFFIC: c_int = -100;
pub const ML_ERROR_NO_VIDEO_FRAME: c_int = -101;
pub const ML_ERROR_UNEXPECTED_EARLY_TERMINATION: c_int = -102;
pub const ML_ERROR_PROTECTED_CONTENT: c_int = -103;
pub const CONN_STATUS_POOR: c_int = 1;

pub const LI_ERR_UNSUPPORTED: c_int = -5501;
pub const LI_TOUCH_EVENT_HOVER: u8 = 0x00;
pub const LI_TOUCH_EVENT_DOWN: u8 = 0x01;
pub const LI_TOUCH_EVENT_UP: u8 = 0x02;
pub const LI_TOUCH_EVENT_MOVE: u8 = 0x03;
pub const LI_TOUCH_EVENT_CANCEL: u8 = 0x04;
pub const LI_TOUCH_EVENT_HOVER_LEAVE: u8 = 0x06;
pub const LI_TOUCH_EVENT_CANCEL_ALL: u8 = 0x07;
pub const LI_ROT_UNKNOWN: u16 = 0xFFFF;
pub const LI_TOOL_TYPE_PEN: u8 = 0x01;
pub const LI_TOOL_TYPE_ERASER: u8 = 0x02;
pub const LI_PEN_BUTTON_PRIMARY: u8 = 0x01;
pub const LI_PEN_BUTTON_SECONDARY: u8 = 0x02;
pub const LI_TILT_UNKNOWN: u8 = 0xFF;
pub const LI_FF_PEN_TOUCH_EVENTS: u32 = 0x01;

pub const BUTTON_ACTION_PRESS: c_char = 0x07;
pub const BUTTON_ACTION_RELEASE: c_char = 0x08;
pub const BUTTON_LEFT: c_int = 0x01;
pub const BUTTON_MIDDLE: c_int = 0x02;
pub const BUTTON_RIGHT: c_int = 0x03;
pub const BUTTON_X1: c_int = 0x04;
pub const BUTTON_X2: c_int = 0x05;

pub const KEY_ACTION_DOWN: c_char = 0x03;
pub const KEY_ACTION_UP: c_char = 0x04;
pub const MODIFIER_SHIFT: c_char = 0x01;
pub const MODIFIER_CTRL: c_char = 0x02;
pub const MODIFIER_ALT: c_char = 0x04;
pub const MODIFIER_META: c_char = 0x08;

pub const A_FLAG: c_int = 0x1000;
pub const B_FLAG: c_int = 0x2000;
pub const X_FLAG: c_int = 0x4000;
pub const Y_FLAG: c_int = 0x8000;
pub const UP_FLAG: c_int = 0x0001;
pub const DOWN_FLAG: c_int = 0x0002;
pub const LEFT_FLAG: c_int = 0x0004;
pub const RIGHT_FLAG: c_int = 0x0008;
pub const LB_FLAG: c_int = 0x0100;
pub const RB_FLAG: c_int = 0x0200;
pub const PLAY_FLAG: c_int = 0x0010;
pub const BACK_FLAG: c_int = 0x0020;
pub const LS_CLK_FLAG: c_int = 0x0040;
pub const RS_CLK_FLAG: c_int = 0x0080;
pub const SPECIAL_FLAG: c_int = 0x0400;
pub const MISC_FLAG: c_int = 0x200000;

pub const LI_CTYPE_XBOX: u8 = 0x01;
pub const LI_CTYPE_NINTENDO: u8 = 0x03;
pub const LI_CCAP_ANALOG_TRIGGERS: u16 = 0x01;
pub const LI_CCAP_RUMBLE: u16 = 0x02;
pub const LI_CCAP_BATTERY_STATE: u16 = 0x40;
pub const LI_BATTERY_STATE_DISCHARGING: u8 = 0x02;
pub const LI_BATTERY_STATE_CHARGING: u8 = 0x03;
pub const LI_BATTERY_STATE_FULL: u8 = 0x05;

#[repr(C)]
pub struct STREAM_CONFIGURATION {
    pub width: c_int,
    pub height: c_int,
    pub fps: c_int,
    pub bitrate: c_int,
    pub packetSize: c_int,
    pub streamingRemotely: c_int,
    pub audioConfiguration: c_int,
    pub supportedVideoFormats: c_int,
    pub clientRefreshRateX100: c_int,
    pub colorSpace: c_int,
    pub colorRange: c_int,
    pub encryptionFlags: c_int,
    pub remoteInputAesKey: [u8; 16],
    pub remoteInputAesIv: [u8; 16],
}

#[repr(C)]
pub struct LENTRY {
    pub next: *mut LENTRY,
    pub data: *mut c_char,
    pub length: c_int,
    pub bufferType: c_int,
}

#[repr(C)]
pub struct DECODE_UNIT {
    pub frameNumber: c_int,
    pub frameType: c_int,
    pub frameHostProcessingLatency: u16,
    pub receiveTimeUs: u64,
    pub enqueueTimeUs: u64,
    pub presentationTimeUs: u64,
    pub rtpTimestamp: u32,
    pub fullLength: c_int,
    pub bufferList: *mut LENTRY,
    pub hdrActive: bool,
    pub colorspace: u8,
}

#[repr(C)]
pub struct DECODER_RENDERER_CALLBACKS {
    pub setup: Option<unsafe extern "C" fn(c_int, c_int, c_int, c_int, *mut c_void, c_int) -> c_int>,
    pub start: Option<unsafe extern "C" fn()>,
    pub stop: Option<unsafe extern "C" fn()>,
    pub cleanup: Option<unsafe extern "C" fn()>,
    pub submitDecodeUnit: Option<unsafe extern "C" fn(*mut DECODE_UNIT) -> c_int>,
    pub capabilities: c_int,
}

#[repr(C)]
pub struct OPUS_MULTISTREAM_CONFIGURATION {
    pub sampleRate: c_int,
    pub channelCount: c_int,
    pub streams: c_int,
    pub coupledStreams: c_int,
    pub samplesPerFrame: c_int,
    pub mapping: [u8; 8],
}

#[repr(C)]
pub struct AUDIO_RENDERER_CALLBACKS {
    pub init: Option<unsafe extern "C" fn(c_int, *const OPUS_MULTISTREAM_CONFIGURATION, *mut c_void, c_int) -> c_int>,
    pub start: Option<unsafe extern "C" fn()>,
    pub stop: Option<unsafe extern "C" fn()>,
    pub cleanup: Option<unsafe extern "C" fn()>,
    pub decodeAndPlaySample: Option<unsafe extern "C" fn(*mut c_char, c_int)>,
    pub capabilities: c_int,
}

#[repr(C)]
pub struct CONNECTION_LISTENER_CALLBACKS {
    pub stageStarting: Option<unsafe extern "C" fn(c_int)>,
    pub stageComplete: Option<unsafe extern "C" fn(c_int)>,
    pub stageFailed: Option<unsafe extern "C" fn(c_int, c_int)>,
    pub connectionStarted: Option<unsafe extern "C" fn()>,
    pub connectionTerminated: Option<unsafe extern "C" fn(c_int)>,
    pub rumble: Option<unsafe extern "C" fn(u16, u16, u16)>,
    pub connectionStatusUpdate: Option<unsafe extern "C" fn(c_int)>,
    pub setHdrMode: Option<unsafe extern "C" fn(bool)>,
    pub rumbleTriggers: Option<unsafe extern "C" fn(u16, u16, u16)>,
    pub setMotionEventState: Option<unsafe extern "C" fn(u16, u8, u16)>,
    pub setControllerLED: Option<unsafe extern "C" fn(u16, u8, u8, u8)>,
    pub setAdaptiveTriggers: Option<unsafe extern "C" fn(u16, u8, u8, u8, *mut u8, *mut u8)>,
}

#[repr(C)]
pub struct SERVER_INFORMATION {
    pub address: *const c_char,
    pub serverInfoAppVersion: *const c_char,
    pub serverInfoGfeVersion: *const c_char,
    pub rtspSessionUrl: *const c_char,
    pub serverCodecModeSupport: c_int,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct RTP_VIDEO_STATS {
    pub packetCountVideo: u32,
    pub packetCountFec: u32,
    pub packetCountFecRecovered: u32,
    pub packetCountFecFailed: u32,
    pub packetCountOOS: u32,
    pub packetCountInvalid: u32,
    pub packetCountFecInvalid: u32,
    pub byteCountReceived: u32,
}

unsafe extern "C" {
    pub fn LiInitializeStreamConfiguration(c: *mut STREAM_CONFIGURATION);
    pub fn LiInitializeVideoCallbacks(c: *mut DECODER_RENDERER_CALLBACKS);
    pub fn LiInitializeAudioCallbacks(c: *mut AUDIO_RENDERER_CALLBACKS);
    pub fn LiInitializeConnectionCallbacks(c: *mut CONNECTION_LISTENER_CALLBACKS);
    pub fn LiInitializeServerInformation(c: *mut SERVER_INFORMATION);
    pub fn LiGetLaunchUrlQueryParameters() -> *const c_char;
    pub fn LiStartConnection(server: *mut SERVER_INFORMATION, stream: *mut STREAM_CONFIGURATION,
        cl: *mut CONNECTION_LISTENER_CALLBACKS, dr: *mut DECODER_RENDERER_CALLBACKS, ar: *mut AUDIO_RENDERER_CALLBACKS,
        render_ctx: *mut c_void, dr_flags: c_int, audio_ctx: *mut c_void, ar_flags: c_int) -> c_int;
    pub fn LiStopConnection();
    pub fn LiInterruptConnection();
    pub fn LiGetStageName(stage: c_int) -> *const c_char;
    pub fn LiGetEstimatedRttInfo(rtt: *mut u32, var: *mut u32) -> bool;
    pub fn LiSendMouseMoveEvent(dx: i16, dy: i16) -> c_int;
    pub fn LiSendMousePositionEvent(x: i16, y: i16, w: i16, h: i16) -> c_int;
    pub fn LiSendTouchEvent(ty: u8, id: u32, x: f32, y: f32, pressure: f32, major: f32, minor: f32, rot: u16) -> c_int;
    pub fn LiSendPenEvent(ty: u8, tool: u8, buttons: u8, x: f32, y: f32, pressure: f32, major: f32, minor: f32, rot: u16, tilt: u8) -> c_int;
    pub fn LiSendMouseButtonEvent(action: c_char, button: c_int) -> c_int;
    pub fn LiSendKeyboardEvent(key: i16, action: c_char, modifiers: c_char) -> c_int;
    pub fn LiSendUtf8TextEvent(text: *const c_char, len: c_uint) -> c_int;
    pub fn LiSendMultiControllerEvent(n: u8, mask: u16, buttons: c_int, lt: u8, rt: u8, lx: i16, ly: i16, rx: i16, ry: i16) -> c_int;
    pub fn LiSendControllerArrivalEvent(n: u8, mask: u16, ty: u8, buttons: u32, caps: u16) -> c_int;
    pub fn LiSendControllerBatteryEvent(n: u8, state: u8, pct: u8) -> c_int;
    pub fn LiSendHighResScrollEvent(amount: i16) -> c_int;
    pub fn LiSendHighResHScrollEvent(amount: i16) -> c_int;
    pub fn LiGetMicroseconds() -> u64;
    pub fn LiGetPendingVideoFrames() -> c_int;
    pub fn LiGetPendingAudioDuration() -> c_int;
    pub fn LiGetRTPVideoStats(s: *mut RTP_VIDEO_STATS);
    pub fn LiRequestIdrFrame();
    pub fn LiGetHostFeatureFlags() -> u32;
    pub fn LiGetPortFlagsFromTerminationErrorCode(err: c_int) -> c_uint;
    pub fn LiGetPortFlagsFromStage(stage: c_int) -> c_uint;
    pub fn LiStringifyPortFlags(flags: c_uint, sep: *const c_char, out: *mut c_char, len: c_int);

    pub fn gp_install_log();
}

// libopus (multistream decoder)
pub enum OpusMSDecoder {}
unsafe extern "C" {
    pub fn opus_multistream_decoder_create(fs: i32, channels: c_int, streams: c_int, coupled: c_int,
        mapping: *const u8, error: *mut c_int) -> *mut OpusMSDecoder;
    pub fn opus_multistream_decode_float(st: *mut OpusMSDecoder, data: *const u8, len: i32, pcm: *mut f32,
        frame_size: c_int, decode_fec: c_int) -> c_int;
    pub fn opus_multistream_decoder_destroy(st: *mut OpusMSDecoder);
}

/// Text of a C string (empty for null).
pub fn cstr(p: *const c_char) -> String {
    if p.is_null() { return String::new(); }
    unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned()
}
