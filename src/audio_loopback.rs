//! Native Windows WASAPI audio capture (Device/Tab Loopback Only, Device + Mic, OR Mic Only) with pre-roll, 16 kHz mono resampling, and configurable VAD gate.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use windows::core::{GUID, HSTRING};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, EDataFlow, IAudioCaptureClient, IAudioClient, IMMDevice,
    IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
    AUDCLNT_STREAMFLAGS_LOOPBACK, DEVICE_STATE_ACTIVE, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED, STGM_READ,
};

pub const TARGET_SAMPLE_RATE: usize = 16_000;
const PRE_ROLL_MS: usize = 350;
const MIN_UTTERANCE_SAMPLES: usize = TARGET_SAMPLE_RATE / 3; // 333ms minimum speech
const MAX_UTTERANCE_SAMPLES: usize = TARGET_SAMPLE_RATE * 24; // 24s safety cap
const WINDOW_MS: usize = 20;

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
const SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSource {
    DeviceOnly,
    DevicePlusMic,
    MicOnly,
}

impl AudioSource {
    pub fn from_id(id: &str) -> Self {
        match id {
            "device_plus_mic" => Self::DevicePlusMic,
            "mic_only" => Self::MicOnly,
            _ => Self::DeviceOnly,
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::DeviceOnly => "device_only",
            Self::DevicePlusMic => "device_plus_mic",
            Self::MicOnly => "mic_only",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::DeviceOnly => "Device Only",
            Self::DevicePlusMic => "Device + Mic",
            Self::MicOnly => "Mic Only",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::DeviceOnly => {
                "Captures ONLY speaker/tab playback via WASAPI loopback (ignores room & your mic)."
            }
            Self::DevicePlusMic => {
                "Captures speaker/tab playback AND your selected microphone simultaneously."
            }
            Self::MicOnly => {
                "Captures ONLY your selected microphone input (useful for solo practice/testing)."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceGate {
    Low,
    Normal,
    Strict,
}

impl VoiceGate {
    pub fn from_id(id: &str) -> Self {
        match id {
            "low" => Self::Low,
            "strict" => Self::Strict,
            _ => Self::Normal,
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Normal => "normal",
            Self::Strict => "strict",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Normal => "Normal",
            Self::Strict => "Strict",
        }
    }

    pub fn rms_start(self) -> f32 {
        match self {
            Self::Low => 0.008,
            Self::Normal => 0.014,
            Self::Strict => 0.025,
        }
    }

    pub fn rms_continue(self) -> f32 {
        match self {
            Self::Low => 0.005,
            Self::Normal => 0.009,
            Self::Strict => 0.015,
        }
    }
}

#[derive(Debug, Clone)]
pub enum AudioEvent {
    Level(f32),
    SpeechState(bool),
    Utterance(Vec<f32>),
    Error(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SampleKind {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
}

#[derive(Debug, Clone, Copy)]
struct CaptureFormat {
    sample_rate: usize,
    channels: usize,
    block_align: usize,
    kind: SampleKind,
}

pub struct LoopbackCapture {
    stop_flag: Arc<AtomicBool>,
    paused_flag: Arc<AtomicBool>,
    force_flush_flag: Arc<AtomicBool>,
    silence_ms_atomic: Arc<AtomicU64>,
    rms_start_bits: Arc<AtomicU32>,
    rms_continue_bits: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl LoopbackCapture {
    pub fn start(
        source: AudioSource,
        mic_device_id: Option<String>,
        voice_gate: VoiceGate,
        silence_ms: u64,
        paused: bool,
        event_tx: async_channel::Sender<AudioEvent>,
    ) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let paused_flag = Arc::new(AtomicBool::new(paused));
        let force_flush_flag = Arc::new(AtomicBool::new(false));
        let silence_ms_atomic = Arc::new(AtomicU64::new(silence_ms));
        let rms_start_bits = Arc::new(AtomicU32::new(voice_gate.rms_start().to_bits()));
        let rms_continue_bits = Arc::new(AtomicU32::new(voice_gate.rms_continue().to_bits()));

        let stop = stop_flag.clone();
        let pause = paused_flag.clone();
        let flush = force_flush_flag.clone();
        let silence = silence_ms_atomic.clone();
        let start_b = rms_start_bits.clone();
        let cont_b = rms_continue_bits.clone();

        let thread = thread::spawn(move || {
            if let Err(err) = run_wasapi_loop(
                source,
                mic_device_id.as_deref(),
                &stop,
                &pause,
                &flush,
                &silence,
                &start_b,
                &cont_b,
                &event_tx,
            ) {
                let _ = event_tx.send_blocking(AudioEvent::Error(err));
            }
        });

        Self {
            stop_flag,
            paused_flag,
            force_flush_flag,
            silence_ms_atomic,
            rms_start_bits,
            rms_continue_bits,
            thread: Some(thread),
        }
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused_flag.store(paused, Ordering::Relaxed);
    }

    pub fn set_silence_ms(&self, ms: u64) {
        self.silence_ms_atomic.store(ms, Ordering::Relaxed);
    }

    pub fn set_voice_gate(&self, gate: VoiceGate) {
        self.rms_start_bits
            .store(gate.rms_start().to_bits(), Ordering::Relaxed);
        self.rms_continue_bits
            .store(gate.rms_continue().to_bits(), Ordering::Relaxed);
    }

    pub fn force_flush(&self) {
        self.force_flush_flag.store(true, Ordering::Relaxed);
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for LoopbackCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

struct ComGuard(bool);
impl ComGuard {
    unsafe fn init_mta() -> Result<Self, String> {
        let hr = CoInitializeEx(None, COINIT_MULTITHREADED);
        if hr.is_ok() {
            Ok(Self(true))
        } else if hr.0 == 0x8001_0106u32 as i32 {
            Ok(Self(false))
        } else {
            Err(format!("COM init failed: {hr:?}"))
        }
    }
}
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub fn enumerate_microphones() -> Vec<AudioDeviceInfo> {
    unsafe {
        let Ok(_com) = ComGuard::init_mta() else {
            return Vec::new();
        };
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return Vec::new();
        };
        let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else {
            return Vec::new();
        };
        let count = collection.GetCount().unwrap_or(0);
        let mut devices = Vec::with_capacity(count as usize);
        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let id = match device.GetId() {
                Ok(pwstr) => {
                    let s = pwstr.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(pwstr.0 as *const c_void));
                    s
                }
                Err(_) => continue,
            };
            if id.is_empty() {
                continue;
            }
            let name = device
                .OpenPropertyStore(STGM_READ)
                .ok()
                .and_then(|store| store.GetValue(&PKEY_Device_FriendlyName).ok())
                .map(|prop| prop.to_string().trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("Microphone {}", i + 1));
            devices.push(AudioDeviceInfo { id, name });
        }
        devices
    }
}

struct WaveFormatGuard(*mut WAVEFORMATEX);
impl Drop for WaveFormatGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CoTaskMemFree(Some(self.0 as *const c_void));
            }
        }
    }
}

unsafe fn parse_capture_format(wfx: &WAVEFORMATEX) -> Result<CaptureFormat, String> {
    let channels = wfx.nChannels as usize;
    let sample_rate = wfx.nSamplesPerSec as usize;
    let block_align = wfx.nBlockAlign as usize;
    let bits = wfx.wBitsPerSample;

    if channels == 0 || sample_rate == 0 || block_align == 0 {
        return Err("Audio device reported an invalid wave format.".to_string());
    }

    let kind = match wfx.wFormatTag {
        WAVE_FORMAT_IEEE_FLOAT if bits == 32 => SampleKind::Float32,
        WAVE_FORMAT_PCM if bits == 16 => SampleKind::Pcm16,
        WAVE_FORMAT_PCM if bits == 24 => SampleKind::Pcm24,
        WAVE_FORMAT_PCM if bits == 32 => SampleKind::Pcm32,
        WAVE_FORMAT_EXTENSIBLE => {
            let ext = &*(wfx as *const WAVEFORMATEX as *const WAVEFORMATEXTENSIBLE);
            let subformat = ext.SubFormat;
            if subformat == SUBTYPE_IEEE_FLOAT && bits == 32 {
                SampleKind::Float32
            } else if subformat == SUBTYPE_PCM && bits == 16 {
                SampleKind::Pcm16
            } else if subformat == SUBTYPE_PCM && bits == 24 {
                SampleKind::Pcm24
            } else if subformat == SUBTYPE_PCM && bits == 32 {
                SampleKind::Pcm32
            } else {
                return Err(format!("Unsupported WASAPI audio format ({bits}-bit)."));
            }
        }
        tag => {
            return Err(format!("Unsupported WASAPI format tag {tag} ({bits}-bit)."));
        }
    };

    Ok(CaptureFormat {
        sample_rate,
        channels,
        block_align,
        kind,
    })
}

fn decode_mono_frames(bytes: &[u8], frames: usize, fmt: CaptureFormat, out: &mut Vec<f32>) {
    out.clear();
    out.reserve(frames);
    let ch = fmt.channels;
    let inv_ch = 1.0 / (ch as f32);

    for frame_idx in 0..frames {
        let frame_offset = frame_idx * fmt.block_align;
        if frame_offset + fmt.block_align > bytes.len() {
            break;
        }
        let mut sum = 0.0f32;
        match fmt.kind {
            SampleKind::Float32 => {
                for c in 0..ch {
                    let i = frame_offset + c * 4;
                    let s = f32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
                    sum += if s.is_finite() { s } else { 0.0 };
                }
            }
            SampleKind::Pcm16 => {
                for c in 0..ch {
                    let i = frame_offset + c * 2;
                    let s = i16::from_le_bytes([bytes[i], bytes[i + 1]]) as f32 / 32768.0;
                    sum += s;
                }
            }
            SampleKind::Pcm24 => {
                for c in 0..ch {
                    let i = frame_offset + c * 3;
                    let raw = ((bytes[i] as i32) << 8)
                        | ((bytes[i + 1] as i32) << 16)
                        | ((bytes[i + 2] as i32) << 24);
                    sum += (raw >> 8) as f32 / 8_388_608.0;
                }
            }
            SampleKind::Pcm32 => {
                for c in 0..ch {
                    let i = frame_offset + c * 4;
                    let s = i32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]])
                        as f32
                        / 2_147_483_648.0;
                    sum += s;
                }
            }
        }
        out.push((sum * inv_ch).clamp(-1.0, 1.0));
    }
}

pub fn linear_resample(input: &[f32], src_rate: usize, dst_rate: usize, out: &mut Vec<f32>) {
    out.clear();
    if input.is_empty() || src_rate == 0 || dst_rate == 0 {
        return;
    }
    if src_rate == dst_rate {
        out.extend_from_slice(input);
        return;
    }
    let ratio = src_rate as f64 / dst_rate as f64;
    let out_len = ((input.len() as f64) / ratio).floor() as usize;
    out.reserve(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let idx = pos as usize;
        let frac = (pos - idx as f64) as f32;
        let a = input[idx];
        let b = input.get(idx + 1).copied().unwrap_or(a);
        out.push(a + (b - a) * frac);
    }
}

pub fn rms_energy(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum_sq: f32 = samples.iter().map(|s| s * s).sum();
    (sum_sq / samples.len() as f32).sqrt()
}

pub struct VadSegmenter {
    pre_roll: VecDeque<f32>,
    pre_roll_cap: usize,
    active_audio: Vec<f32>,
    speaking: bool,
    silence_samples: usize,
    pending_16k: Vec<f32>,
}

impl VadSegmenter {
    pub fn new() -> Self {
        let pre_roll_cap = (TARGET_SAMPLE_RATE * PRE_ROLL_MS) / 1000;
        Self {
            pre_roll: VecDeque::with_capacity(pre_roll_cap + 512),
            pre_roll_cap,
            active_audio: Vec::with_capacity(TARGET_SAMPLE_RATE * 10),
            speaking: false,
            silence_samples: 0,
            pending_16k: Vec::with_capacity(1024),
        }
    }

    pub fn reset(&mut self) {
        self.pre_roll.clear();
        self.active_audio.clear();
        self.speaking = false;
        self.silence_samples = 0;
        self.pending_16k.clear();
    }

    pub fn push_16k(
        &mut self,
        samples: &[f32],
        silence_threshold_ms: u64,
        rms_start: f32,
        rms_continue: f32,
        force_flush: bool,
    ) -> (f32, Option<bool>, Option<Vec<f32>>) {
        self.pending_16k.extend_from_slice(samples);
        let window_len = (TARGET_SAMPLE_RATE * WINDOW_MS) / 1000;
        let silence_limit = ((TARGET_SAMPLE_RATE as u64 * silence_threshold_ms) / 1000) as usize;

        let mut max_rms = 0.0f32;
        let mut state_change = None;
        let mut completed = None;

        while self.pending_16k.len() >= window_len {
            let chunk: Vec<f32> = self.pending_16k.drain(..window_len).collect();
            let rms = rms_energy(&chunk);
            if rms > max_rms {
                max_rms = rms;
            }

            if !self.speaking {
                for &s in &chunk {
                    if self.pre_roll.len() >= self.pre_roll_cap {
                        self.pre_roll.pop_front();
                    }
                    self.pre_roll.push_back(s);
                }
                if rms >= rms_start {
                    self.speaking = true;
                    self.silence_samples = 0;
                    self.active_audio.clear();
                    self.active_audio.extend(self.pre_roll.iter().copied());
                    self.pre_roll.clear();
                    state_change = Some(true);
                }
            } else {
                self.active_audio.extend_from_slice(&chunk);
                if rms >= rms_continue {
                    self.silence_samples = 0;
                } else {
                    self.silence_samples += chunk.len();
                }

                if self.silence_samples >= silence_limit
                    || self.active_audio.len() >= MAX_UTTERANCE_SAMPLES
                {
                    self.speaking = false;
                    self.silence_samples = 0;
                    state_change = Some(false);
                    if self.active_audio.len() >= MIN_UTTERANCE_SAMPLES {
                        completed = Some(std::mem::take(&mut self.active_audio));
                    } else {
                        self.active_audio.clear();
                    }
                }
            }
        }

        if force_flush && !self.active_audio.is_empty() {
            if !self.pending_16k.is_empty() {
                self.active_audio.extend_from_slice(&self.pending_16k);
                self.pending_16k.clear();
            }
            self.speaking = false;
            self.silence_samples = 0;
            state_change = Some(false);
            if self.active_audio.len() >= MIN_UTTERANCE_SAMPLES {
                completed = Some(std::mem::take(&mut self.active_audio));
            } else {
                self.active_audio.clear();
            }
        } else if force_flush && !self.pre_roll.is_empty() {
            let buffered: Vec<f32> = self.pre_roll.drain(..).collect();
            if buffered.len() >= MIN_UTTERANCE_SAMPLES {
                completed = Some(buffered);
            }
        }

        (max_rms, state_change, completed)
    }
}

struct CaptureStream {
    audio_client: IAudioClient,
    capture_client: IAudioCaptureClient,
    fmt: CaptureFormat,
    mono_buf: Vec<f32>,
    resampled_buf: Vec<f32>,
}

impl CaptureStream {
    unsafe fn open(
        enumerator: &IMMDeviceEnumerator,
        flow: EDataFlow,
        device_id: Option<&str>,
        loopback: bool,
    ) -> Result<Self, String> {
        let device: IMMDevice = match device_id.filter(|id| !id.is_empty() && flow == eCapture) {
            Some(id) => enumerator
                .GetDevice(&HSTRING::from(id))
                .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))
                .map_err(|e| format!("Microphone unavailable: {e}"))?,
            None => enumerator
                .GetDefaultAudioEndpoint(flow, eConsole)
                .map_err(|e| match flow {
                    f if f == eRender => format!("No default speaker/tab output found: {e}"),
                    _ => format!("No default microphone found: {e}"),
                })?,
        };

        let audio_client: IAudioClient = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("Could not activate audio client: {e}"))?;

        let pwfx = audio_client
            .GetMixFormat()
            .map_err(|e| format!("GetMixFormat failed: {e}"))?;
        let _wfx_guard = WaveFormatGuard(pwfx);
        let fmt = parse_capture_format(&*pwfx)?;

        let flags = if loopback {
            AUDCLNT_STREAMFLAGS_LOOPBACK
        } else {
            0
        };

        audio_client
            .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 10_000_000, 0, pwfx, None)
            .map_err(|e| format!("WASAPI Initialize failed: {e}"))?;

        let capture_client: IAudioCaptureClient = audio_client
            .GetService()
            .map_err(|e| format!("IAudioCaptureClient unavailable: {e}"))?;

        audio_client
            .Start()
            .map_err(|e| format!("WASAPI Start failed: {e}"))?;

        Ok(Self {
            audio_client,
            capture_client,
            fmt,
            mono_buf: Vec::with_capacity(4096),
            resampled_buf: Vec::with_capacity(2048),
        })
    }

    unsafe fn drain_16k(&mut self, paused: bool, stop_flag: &AtomicBool, out: &mut VecDeque<f32>) -> bool {
        let mut any = false;
        let mut packet_len = self.capture_client.GetNextPacketSize().unwrap_or(0);
        while packet_len > 0 && !stop_flag.load(Ordering::Relaxed) {
            let mut data_ptr: *mut u8 = std::ptr::null_mut();
            let mut num_frames: u32 = 0;
            let mut flags: u32 = 0;

            if self
                .capture_client
                .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                .is_err()
            {
                break;
            }

            if !paused && num_frames > 0 {
                let silent = (flags & (AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)) != 0;
                if silent || data_ptr.is_null() {
                    self.mono_buf.clear();
                    self.mono_buf.resize(num_frames as usize, 0.0);
                } else {
                    let byte_len = num_frames as usize * self.fmt.block_align;
                    let slice = std::slice::from_raw_parts(data_ptr, byte_len);
                    decode_mono_frames(slice, num_frames as usize, self.fmt, &mut self.mono_buf);
                }
                linear_resample(
                    &self.mono_buf,
                    self.fmt.sample_rate,
                    TARGET_SAMPLE_RATE,
                    &mut self.resampled_buf,
                );
                if !self.resampled_buf.is_empty() {
                    out.extend(self.resampled_buf.iter().copied());
                    any = true;
                }
            }

            let _ = self.capture_client.ReleaseBuffer(num_frames);
            packet_len = self.capture_client.GetNextPacketSize().unwrap_or(0);
        }
        any
    }

    unsafe fn stop(&self) {
        let _ = self.audio_client.Stop();
    }
}

pub fn mix_dual_queues(dev_q: &mut VecDeque<f32>, mic_q: &mut VecDeque<f32>, out: &mut Vec<f32>) {
    out.clear();
    while let (Some(d), Some(m)) = (dev_q.front().copied(), mic_q.front().copied()) {
        dev_q.pop_front();
        mic_q.pop_front();
        out.push((d + m).clamp(-1.0, 1.0));
    }

    // Windows WASAPI loopback emits 0 packets when no playback audio is active;
    // drain whichever queue has buffered >= 20 ms so neither source stalls.
    let single_window = (TARGET_SAMPLE_RATE * WINDOW_MS) / 1000;
    if dev_q.is_empty() && mic_q.len() >= single_window {
        out.extend(mic_q.drain(..));
    } else if mic_q.is_empty() && dev_q.len() >= single_window {
        out.extend(dev_q.drain(..));
    }
}

fn run_wasapi_loop(
    source: AudioSource,
    mic_device_id: Option<&str>,
    stop_flag: &AtomicBool,
    paused_flag: &AtomicBool,
    force_flush_flag: &AtomicBool,
    silence_ms_atomic: &AtomicU64,
    rms_start_bits: &AtomicU32,
    rms_continue_bits: &AtomicU32,
    event_tx: &async_channel::Sender<AudioEvent>,
) -> Result<(), String> {
    unsafe {
        let _com_guard = ComGuard::init_mta()?;

        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
                .map_err(|e| format!("Audio device enumerator failed: {e}"))?;

        let mut dev_stream = if matches!(source, AudioSource::DeviceOnly | AudioSource::DevicePlusMic) {
            Some(CaptureStream::open(&enumerator, eRender, None, true)?)
        } else {
            None
        };

        let mut mic_stream = if matches!(source, AudioSource::MicOnly | AudioSource::DevicePlusMic) {
            Some(CaptureStream::open(&enumerator, eCapture, mic_device_id, false)?)
        } else {
            None
        };

        let mut dev_q = VecDeque::<f32>::with_capacity(4096);
        let mut mic_q = VecDeque::<f32>::with_capacity(4096);
        let mut mixed_buf = Vec::<f32>::with_capacity(4096);
        let mut vad = VadSegmenter::new();
        let mut last_level_sent = Instant::now();
        let mut was_paused = paused_flag.load(Ordering::Relaxed);

        while !stop_flag.load(Ordering::Relaxed) {
            let paused = paused_flag.load(Ordering::Relaxed);
            if paused && !was_paused {
                vad.reset();
                dev_q.clear();
                mic_q.clear();
                let _ = event_tx.send_blocking(AudioEvent::SpeechState(false));
                let _ = event_tx.send_blocking(AudioEvent::Level(0.0));
            }
            was_paused = paused;

            let rms_start = f32::from_bits(rms_start_bits.load(Ordering::Relaxed));
            let rms_continue = f32::from_bits(rms_continue_bits.load(Ordering::Relaxed));

            let got_dev = dev_stream
                .as_mut()
                .is_some_and(|s| s.drain_16k(paused, stop_flag, &mut dev_q));
            let got_mic = mic_stream
                .as_mut()
                .is_some_and(|s| s.drain_16k(paused, stop_flag, &mut mic_q));

            if !got_dev && !got_mic {
                if !paused && force_flush_flag.swap(false, Ordering::Relaxed) {
                    let (_, st, utt) = vad.push_16k(
                        &[],
                        silence_ms_atomic.load(Ordering::Relaxed),
                        rms_start,
                        rms_continue,
                        true,
                    );
                    if let Some(s) = st {
                        let _ = event_tx.send_blocking(AudioEvent::SpeechState(s));
                    }
                    if let Some(audio) = utt {
                        let _ = event_tx.send_blocking(AudioEvent::Utterance(audio));
                    }
                }
                thread::sleep(Duration::from_millis(12));
                continue;
            }

            if paused {
                dev_q.clear();
                mic_q.clear();
                continue;
            }

            match source {
                AudioSource::DeviceOnly => {
                    mixed_buf.clear();
                    mixed_buf.extend(dev_q.drain(..));
                }
                AudioSource::MicOnly => {
                    mixed_buf.clear();
                    mixed_buf.extend(mic_q.drain(..));
                }
                AudioSource::DevicePlusMic => {
                    mix_dual_queues(&mut dev_q, &mut mic_q, &mut mixed_buf);
                }
            }

            if mixed_buf.is_empty() {
                continue;
            }

            let flush = force_flush_flag.swap(false, Ordering::Relaxed);
            let silence_ms = silence_ms_atomic.load(Ordering::Relaxed);
            let (rms, speech_change, utterance) =
                vad.push_16k(&mixed_buf, silence_ms, rms_start, rms_continue, flush);

            if last_level_sent.elapsed() >= Duration::from_millis(80) {
                last_level_sent = Instant::now();
                let normalized = (rms * 14.0).clamp(0.0, 1.0);
                let _ = event_tx.send_blocking(AudioEvent::Level(normalized));
            }
            if let Some(speaking) = speech_change {
                let _ = event_tx.send_blocking(AudioEvent::SpeechState(speaking));
            }
            if let Some(audio) = utterance {
                let _ = event_tx.send_blocking(AudioEvent::Utterance(audio));
            }
        }

        if let Some(s) = dev_stream {
            s.stop();
        }
        if let Some(s) = mic_stream {
            s.stop();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_48k_to_16k() {
        let input = vec![0.5f32; 4800];
        let mut out = Vec::new();
        linear_resample(&input, 48_000, 16_000, &mut out);
        assert_eq!(out.len(), 1600);
        assert!((out[0] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn vad_emits_utterance_after_silence() {
        let mut vad = VadSegmenter::new();
        let speech: Vec<f32> = (0..8000)
            .map(|i| if i % 2 == 0 { 0.1 } else { -0.1 })
            .collect();
        let (_, started, utt1) = vad.push_16k(&speech, 600, 0.014, 0.009, false);
        assert_eq!(started, Some(true));
        assert!(utt1.is_none());

        let silence = vec![0.0f32; 11_200];
        let (_, ended, utt2) = vad.push_16k(&silence, 600, 0.014, 0.009, false);
        assert_eq!(ended, Some(false));
        assert!(utt2.is_some());
        assert!(utt2.unwrap().len() >= MIN_UTTERANCE_SAMPLES);
    }

    #[test]
    fn mixes_dual_queues_and_drains_idle_branch() {
        let mut dev = VecDeque::from(vec![0.4f32, 0.8]);
        let mut mic = VecDeque::from(vec![0.3f32, 0.5, 0.1]);
        let mut out = Vec::new();
        mix_dual_queues(&mut dev, &mut mic, &mut out);
        assert_eq!(out.len(), 2);
        assert!((out[0] - 0.7).abs() < 1e-5);
        assert!((out[1] - 1.0).abs() < 1e-5);
        assert_eq!(mic.len(), 1);

        // When loopback is silent, >= 320 mic samples drain cleanly
        for _ in 0..320 {
            mic.push_back(0.2);
        }
        mix_dual_queues(&mut dev, &mut mic, &mut out);
        assert_eq!(out.len(), 321);
        assert!(mic.is_empty());
    }
}
