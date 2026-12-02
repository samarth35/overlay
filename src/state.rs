//! Shared GPUI application state for both Interview (Voice) and Assessment (Choice) modes.

use crate::answers::{answer_question, collapse_whitespace, Answer, AnswerError};
use crate::audio_loopback::{
    enumerate_microphones, AudioDeviceInfo, AudioEvent, AudioSource, LoopbackCapture, VoiceGate,
};
use crate::deepseek::{stream_reply, validate_deepseek_key, ChatTurn, Profile, ReplyLength};
use crate::deepseek_vision::vision_answer;
use crate::key_store::{load_settings, save_settings, UserSettings};
use crate::page_scroll::scroll_page;
use crate::screen_ocr::{capture, change_score, sample, CaptureRegion};
use crate::stt_parakeet::{ensure_parakeet_installed, is_parakeet_installed, ParakeetServer};
use crate::tesseract_ocr::{available as tesseract_available, read_tesseract};
use crate::theme::ThemeMode;
use crate::win32_overlay::{
    active_monitor, active_monitor_for_region, apply_floating_window_rect,
    compute_floating_window_rect, configure_click_through_overlay, get_foreground_window,
    hide_window, is_window_minimized, is_window_visible, minimize_window, monitor_from_window,
    monitor_rect, pointer_held, restore_window, set_capture_stealth, window_rect, HotkeyCommand,
    TOTAL_HOTKEYS,
};
use gpui::{AnyWindowHandle, App, Entity, ScrollHandle};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const NUDGE_STEP: i32 = 40;
const PANEL_WIDTH: i32 = 620;
const PANEL_HEIGHT: i32 = 360;

pub const WATCH_TICK_MS: u64 = 400;
const WATCH_CELL_DELTA: u8 = 8;
const WATCH_MOTION: f64 = 0.015;
const WATCH_TRIGGER: f64 = 0.025;
const WATCH_ABSORB: f64 = 0.015;
const WATCH_MIN_MEAN: f64 = 0.5;
const WATCH_SETTLE: Duration = Duration::from_millis(700);
const WATCH_COOLDOWN: Duration = Duration::from_millis(1200);
pub const SENSITIVITY_STEPS: [f64; 6] = [1.8, 1.4, 1.15, 1.0, 0.8, 0.6];
pub const DEFAULT_SENSITIVITY: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMode {
    Interview,
    Assessment,
}

impl AppMode {
    pub fn from_id(id: &str) -> Self {
        match id {
            "assessment" => Self::Assessment,
            _ => Self::Interview,
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::Interview => "interview",
            Self::Assessment => "assessment",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Interview => "Interview (Voice)",
            Self::Assessment => "Assessment (Choice)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuestionSource {
    Vision,
    Tesseract,
}

impl QuestionSource {
    pub fn from_id(id: &str) -> Self {
        match id {
            "tesseract" => Self::Tesseract,
            _ => Self::Vision,
        }
    }

    pub fn as_id(self) -> &'static str {
        match self {
            Self::Vision => "vision",
            Self::Tesseract => "tesseract",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Vision => "Vision",
            Self::Tesseract => "Tesseract",
        }
    }

    pub fn description(self) -> String {
        match self {
            Self::Vision => {
                "Reads text, diagrams and image options directly from the screenshot.".to_string()
            }
            Self::Tesseract => {
                let mut msg = "Reads English text locally via OCR, then answers from text.".to_string();
                if !tesseract_available() {
                    msg.push_str(" Unavailable without ocr_runtime next to the app.");
                }
                msg
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Ready,
    Busy,
    Warn,
    Error,
}

#[derive(Debug, Clone)]
pub struct ReviewResult {
    pub answer: Option<Answer>,
    pub recognized_text: Option<String>,
    pub error: String,
}

#[derive(Debug, Clone)]
pub enum WorkerOutput {
    // Voice / Interview events
    SttProgress(String),
    SttReady,
    SttFailed(String),
    AudioLevel(f32),
    SpeechActive(bool),
    Transcribing(u64),
    TranscriptReady { turn_id: u64, heard: String },
    ReplyChunk { turn_id: u64, text: String },
    ReplyDone { turn_id: u64, heard: String, reply: String },
    TurnIgnored { turn_id: u64 },
    WorkerError(String),
    // Assessment / Choice events
    AssessmentReview(ReviewResult),
    AssessmentError(String),
    ScrollFailed,
}

#[derive(Clone)]
struct PromptSnapshot {
    api_key: String,
    profile: Profile,
    reply_length: ReplyLength,
    custom_context: String,
    history: Vec<ChatTurn>,
}

struct ActiveRuntime {
    loopback: Option<LoopbackCapture>,
    server: Option<Arc<ParakeetServer>>,
    reply_queue: Arc<Mutex<()>>,
    snapshot: Arc<Mutex<PromptSnapshot>>,
}

impl ActiveRuntime {
    fn new(snapshot: PromptSnapshot) -> Self {
        Self {
            loopback: None,
            server: None,
            reply_queue: Arc::new(Mutex::new(())),
            snapshot: Arc::new(Mutex::new(snapshot)),
        }
    }

    fn shutdown(&mut self) {
        if let Some(mut cap) = self.loopback.take() {
            cap.stop();
        }
        self.server = None;
    }
}

pub struct AppState {
    // App mode & shared overlay preferences (best of both, identical across both modes)
    pub app_mode: AppMode,
    pub theme: ThemeMode,
    pub opacity_pct: u8,
    pub font_size: u8,
    pub stealth_enabled: bool,
    pub api_key: String,
    pub show_api_key: bool,
    pub save_seq: u64,

    // Voice / Interview state
    pub profile: Profile,
    pub reply_length: ReplyLength,
    pub audio_source: AudioSource,
    pub mic_device_id: String,
    pub available_mics: Vec<AudioDeviceInfo>,
    pub voice_gate: VoiceGate,
    pub show_heard: bool,
    pub custom_context: String,
    pub silence_ms: u64,

    pub session_active: bool,
    pub starting_session: bool,
    pub listening_paused: bool,
    pub stt_installed: bool,
    pub stt_downloading: bool,
    pub stt_progress: String,
    pub audio_level: f32,
    pub speech_active: bool,
    pub busy_transcribing: bool,
    pub busy_replying: bool,

    pub turns: Vec<ChatTurn>,
    pub active_turn_idx: Option<usize>,
    pub live_heard: String,
    pub live_reply: String,
    pub live_turn_id: u64,

    // Assessment / Choice state
    pub question_source: QuestionSource,
    pub auto_answer: bool,
    pub watch_enabled: bool,
    pub watch_level: usize,
    pub watch_baseline: Option<Vec<Option<u8>>>,
    pub watch_last: Option<Vec<Option<u8>>>,
    pub watch_until: Instant,
    pub watch_pending: bool,
    pub watch_info: String,
    pub sensitivity_info: String,
    pub region: Option<CaptureRegion>,
    pub review_text: Option<String>,
    pub assessment_busy: bool,
    pub capturing_pending: bool,
    pub picker_open: bool,
    pub assessment_heading: String,
    pub assessment_description: String,
    pub assessment_answer: Option<Answer>,

    // Floating overlay visibility & geometry
    pub panel_visible: bool,
    pub bubble_visible: bool,
    pub bubble_anchor: Option<(i32, i32)>,
    pub panel_anchor: Option<(i32, i32)>,
    pub monitor: isize,
    pub panel_scroll: ScrollHandle,

    pub status: String,
    pub status_kind: StatusKind,
    pub hotkey_registered: usize,

    pub setup_window: Option<AnyWindowHandle>,
    pub setup_hwnd: isize,
    pub bubble_window: Option<AnyWindowHandle>,
    pub bubble_hwnd: isize,
    pub panel_window: Option<AnyWindowHandle>,
    pub panel_hwnd: isize,
    pub picker_window: Option<AnyWindowHandle>,
    pub picker_hwnd: isize,

    pub worker_tx: async_channel::Sender<WorkerOutput>,
    runtime: Arc<Mutex<ActiveRuntime>>,
}

impl AppState {
    pub fn new(
        hotkey_registered: usize,
        worker_tx: async_channel::Sender<WorkerOutput>,
    ) -> Self {
        let mut settings = load_settings();
        if settings.api_key.is_empty() {
            if let Ok(env_key) = std::env::var("DEEPSEEK_API_KEY") {
                let trimmed = env_key.trim().to_string();
                if !trimmed.is_empty() {
                    settings.api_key = trimmed;
                }
            }
        }

        let app_mode = AppMode::from_id(&settings.app_mode);
        let profile = Profile::from_id(&settings.profile);
        let reply_length = ReplyLength::from_id(&settings.reply_length);
        let audio_source = AudioSource::from_id(&settings.audio_source);
        let voice_gate = VoiceGate::from_id(&settings.voice_gate);
        let question_source = QuestionSource::from_id(&settings.assessment_source);
        let stt_installed = is_parakeet_installed();
        let available_mics = enumerate_microphones();

        let snapshot = PromptSnapshot {
            api_key: settings.api_key.clone(),
            profile,
            reply_length,
            custom_context: settings.custom_context.clone(),
            history: Vec::new(),
        };

        let mut state = Self {
            app_mode,
            theme: ThemeMode::Dark,
            opacity_pct: settings.opacity_pct,
            font_size: settings.font_size,
            stealth_enabled: true,
            api_key: settings.api_key,
            show_api_key: false,
            save_seq: 0,

            profile,
            reply_length,
            audio_source,
            mic_device_id: settings.mic_device_id,
            available_mics,
            voice_gate,
            show_heard: settings.show_heard,
            custom_context: settings.custom_context,
            silence_ms: settings.silence_ms,

            session_active: false,
            starting_session: false,
            listening_paused: false,
            stt_installed,
            stt_downloading: false,
            stt_progress: if stt_installed {
                "Parakeet TDT 0.6B v3 INT8 ready locally".to_string()
            } else {
                "Parakeet TDT 0.6B v3 INT8 (~640 MB) downloads automatically on first Start"
                    .to_string()
            },
            audio_level: 0.0,
            speech_active: false,
            busy_transcribing: false,
            busy_replying: false,
            turns: Vec::new(),
            active_turn_idx: None,
            live_heard: String::new(),
            live_reply: String::new(),
            live_turn_id: 0,

            question_source,
            auto_answer: settings.auto_answer,
            watch_enabled: false,
            watch_level: settings.watch_level.min(SENSITIVITY_STEPS.len() - 1),
            watch_baseline: None,
            watch_last: None,
            watch_until: Instant::now(),
            watch_pending: false,
            watch_info: String::new(),
            sensitivity_info: String::new(),
            region: None,
            review_text: None,
            assessment_busy: false,
            capturing_pending: false,
            picker_open: false,
            assessment_heading: "ANSWER".to_string(),
            assessment_description: String::new(),
            assessment_answer: None,

            panel_visible: false,
            bubble_visible: false,
            bubble_anchor: None,
            panel_anchor: None,
            monitor: 0,
            panel_scroll: ScrollHandle::new(),
            status: String::new(),
            status_kind: StatusKind::Ready,
            hotkey_registered,
            setup_window: None,
            setup_hwnd: 0,
            bubble_window: None,
            bubble_hwnd: 0,
            panel_window: None,
            panel_hwnd: 0,
            picker_window: None,
            picker_hwnd: 0,
            worker_tx,
            runtime: Arc::new(Mutex::new(ActiveRuntime::new(snapshot))),
        };
        state.refresh_sensitivity();
        state.set_ready_status();
        state
    }

    pub fn refresh_microphones(&mut self) {
        self.available_mics = enumerate_microphones();
    }

    pub fn selected_mic_label(&self) -> String {
        if self.mic_device_id.is_empty() {
            return "System Default Microphone".to_string();
        }
        self.available_mics
            .iter()
            .find(|d| d.id == self.mic_device_id)
            .map(|d| d.name.clone())
            .unwrap_or_else(|| "System Default (saved mic unplugged)".to_string())
    }

    pub fn set_app_mode(&mut self, mode: AppMode, cx: &mut App) {
        if self.app_mode == mode {
            return;
        }
        if self.session_active || self.starting_session {
            self.stop_session(cx);
        }
        self.watch_enabled = false;
        self.watch_pending = false;
        self.hide_panel();
        self.hide_bubble();
        self.app_mode = mode;
        self.set_ready_status();
        self.refresh_overlay_windows(cx);
    }

    pub fn sync_snapshot(&self) {
        if let Ok(rt) = self.runtime.lock() {
            if let Ok(mut snap) = rt.snapshot.lock() {
                snap.api_key = self.api_key.trim().to_string();
                snap.profile = self.profile;
                snap.reply_length = self.reply_length;
                snap.custom_context = self.custom_context.clone();
                snap.history = self.turns.clone();
            }
        }
    }

    pub fn save_settings_now(&mut self) {
        self.sync_snapshot();
        let settings = UserSettings {
            app_mode: self.app_mode.as_id().to_string(),
            api_key: self.api_key.trim().to_string(),
            custom_context: self.custom_context.clone(),
            profile: self.profile.as_id().to_string(),
            silence_ms: self.silence_ms,
            opacity_pct: self.opacity_pct,
            font_size: self.font_size,
            reply_length: self.reply_length.as_id().to_string(),
            audio_source: self.audio_source.as_id().to_string(),
            mic_device_id: self.mic_device_id.clone(),
            voice_gate: self.voice_gate.as_id().to_string(),
            show_heard: self.show_heard,
            assessment_source: self.question_source.as_id().to_string(),
            auto_answer: self.auto_answer,
            watch_level: self.watch_level,
        };
        if let Err(err) = save_settings(&settings) {
            self.status = format!("Save error: {err}");
            self.status_kind = StatusKind::Error;
        }
    }

    pub fn set_ready_status(&mut self) {
        let missing = TOTAL_HOTKEYS.saturating_sub(self.hotkey_registered);
        match self.app_mode {
            AppMode::Interview => {
                if self.session_active {
                    let src_label = match self.audio_source {
                        AudioSource::DeviceOnly => "device/tab audio",
                        AudioSource::DevicePlusMic => "device + mic",
                        AudioSource::MicOnly => "microphone",
                    };
                    if self.listening_paused {
                        self.status = "Paused · Ctrl+Shift+F10 to resume".to_string();
                        self.status_kind = StatusKind::Warn;
                    } else if self.busy_replying {
                        self.status = "DeepSeek V4.1 Flash replying…".to_string();
                        self.status_kind = StatusKind::Busy;
                    } else if self.busy_transcribing {
                        self.status = "Parakeet transcribing…".to_string();
                        self.status_kind = StatusKind::Busy;
                    } else if self.speech_active {
                        self.status = format!("Hearing {src_label}…");
                        self.status_kind = StatusKind::Busy;
                    } else {
                        self.status = format!("Listening ({src_label})");
                        self.status_kind = StatusKind::Ready;
                    }
                    return;
                }
            }
            AppMode::Assessment => {
                if self.assessment_busy {
                    self.status = "Reading & solving question…".to_string();
                    self.status_kind = StatusKind::Busy;
                    return;
                }
                let watching = if self.watch_enabled {
                    " · watching for new questions"
                } else {
                    ""
                };
                if missing == 0 {
                    self.status = format!("Ready{watching}");
                    self.status_kind = StatusKind::Ready;
                } else {
                    self.status = format!("Ready ({missing} hotkeys owned by another app){watching}");
                    self.status_kind = StatusKind::Warn;
                }
                return;
            }
        }

        if missing == 0 {
            self.status = "Ready".to_string();
            self.status_kind = StatusKind::Ready;
        } else {
            self.status = format!("Ready ({missing} hotkeys owned by another app)");
            self.status_kind = StatusKind::Warn;
        }
    }

    pub fn refresh_overlay_windows(&self, cx: &mut App) {
        if let Some(handle) = self.bubble_window {
            let _ = handle.update(cx, |_, window, _| window.refresh());
        }
        if let Some(handle) = self.panel_window {
            let _ = handle.update(cx, |_, window, _| window.refresh());
        }
    }

    pub fn apply_stealth(&self) {
        set_capture_stealth(self.setup_hwnd, self.stealth_enabled);
        set_capture_stealth(self.panel_hwnd, self.stealth_enabled);
        set_capture_stealth(self.bubble_hwnd, self.stealth_enabled);
        if self.picker_hwnd != 0 {
            set_capture_stealth(self.picker_hwnd, self.stealth_enabled);
        }
    }

    fn current_monitor(&self) -> isize {
        if self.monitor != 0 {
            self.monitor
        } else if self.app_mode == AppMode::Assessment {
            active_monitor_for_region(self.region)
        } else {
            active_monitor()
        }
    }

    pub fn show_panel(
        &mut self,
        anchor_override: Option<(i32, i32)>,
        cx: &mut App,
    ) -> Result<(), String> {
        if self.panel_hwnd == 0 {
            return Err("Floating panel handle not ready.".to_string());
        }
        configure_click_through_overlay(self.panel_hwnd);
        set_capture_stealth(self.panel_hwnd, self.stealth_enabled);
        let mon = self.current_monitor();
        let anchor = anchor_override.or(self.panel_anchor).or(self.bubble_anchor);
        let (x, y, w, h) = compute_floating_window_rect(
            self.panel_hwnd,
            mon,
            anchor,
            (PANEL_WIDTH, PANEL_HEIGHT),
        )?;
        self.panel_anchor = Some((x, y));
        self.panel_visible = true;
        let hwnd = self.panel_hwnd;
        let handle = self.panel_window;
        cx.spawn(async move |cx| {
            let _ = apply_floating_window_rect(hwnd, x, y, w, h);
            if let Some(handle) = handle {
                let _ = cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                });
            }
        })
        .detach();
        self.refresh_overlay_windows(cx);
        Ok(())
    }

    pub fn hide_panel(&mut self) {
        hide_window(self.panel_hwnd);
        self.panel_visible = false;
    }

    pub fn show_bubble(&mut self, cx: &mut App) -> Result<(), String> {
        if self.bubble_hwnd == 0 {
            return Err("Dot window handle not ready.".to_string());
        }
        configure_click_through_overlay(self.bubble_hwnd);
        set_capture_stealth(self.bubble_hwnd, self.stealth_enabled);
        let mon = self.current_monitor();
        let (x, y, w, h) =
            compute_floating_window_rect(self.bubble_hwnd, mon, self.bubble_anchor, (24, 24))?;
        self.bubble_anchor = Some((x, y));
        self.bubble_visible = true;
        let hwnd = self.bubble_hwnd;
        let handle = self.bubble_window;
        cx.spawn(async move |cx| {
            let _ = apply_floating_window_rect(hwnd, x, y, w, h);
            if let Some(handle) = handle {
                let _ = cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, _| window.refresh());
                });
            }
        })
        .detach();
        self.refresh_overlay_windows(cx);
        Ok(())
    }

    pub fn hide_bubble(&mut self) {
        hide_window(self.bubble_hwnd);
        self.bubble_visible = false;
    }

    pub fn toggle_panel_or_bubble(&mut self, cx: &mut App) {
        if self.panel_visible {
            self.hide_panel();
            let _ = self.show_bubble(cx);
        } else {
            self.hide_bubble();
            let _ = self.show_panel(None, cx);
        }
    }

    pub fn toggle_setup_window(&mut self) {
        if self.setup_hwnd == 0 {
            return;
        }
        if is_window_minimized(self.setup_hwnd) {
            restore_window(self.setup_hwnd);
        } else {
            minimize_window(self.setup_hwnd);
        }
    }

    pub fn scroll_panel(&self, direction: i32) {
        let max_offset = self.panel_scroll.max_offset();
        if max_offset.height <= gpui::px(0.5) {
            return;
        }
        let current = self.panel_scroll.offset();
        let bounds = self.panel_scroll.bounds();
        let page = (bounds.size.height * 0.75).max(gpui::px(90.0));
        let mut next_y = if direction > 0 {
            current.y - page
        } else {
            current.y + page
        };
        let min_y = -max_offset.height;
        if next_y < min_y {
            next_y = min_y;
        }
        if next_y > gpui::px(0.0) {
            next_y = gpui::px(0.0);
        }
        self.panel_scroll.set_offset(gpui::point(current.x, next_y));
    }

    pub fn scroll_assessment(&mut self, direction: i32) {
        self.reset_watch();
        if self.panel_visible {
            self.scroll_panel(direction);
            return;
        }
        let tx = self.worker_tx.clone();
        thread::spawn(move || {
            if scroll_page(direction).is_none() {
                let _ = tx.send_blocking(WorkerOutput::ScrollFailed);
            }
        });
    }

    pub fn nudge(&mut self, cmd: HotkeyCommand, cx: &mut App) {
        let (dx, dy) = match cmd {
            HotkeyCommand::Left => (-NUDGE_STEP, 0),
            HotkeyCommand::Right => (NUDGE_STEP, 0),
            HotkeyCommand::Up => (0, -NUDGE_STEP),
            HotkeyCommand::Down => (0, NUDGE_STEP),
            _ => return,
        };
        let mon = self.current_monitor();
        if self.panel_visible {
            let base = self.panel_anchor.unwrap_or((100, 100));
            let _ = self.show_panel(Some((base.0 + dx, base.1 + dy)), cx);
        } else if self.bubble_visible {
            let base = self.bubble_anchor.unwrap_or((100, 100));
            if let Ok((x, y, w, h)) = compute_floating_window_rect(
                self.bubble_hwnd,
                mon,
                Some((base.0 + dx, base.1 + dy)),
                (24, 24),
            ) {
                self.bubble_anchor = Some((x, y));
                let hwnd = self.bubble_hwnd;
                let handle = self.bubble_window;
                cx.spawn(async move |cx| {
                    let _ = apply_floating_window_rect(hwnd, x, y, w, h);
                    if let Some(handle) = handle {
                        let _ = cx.update(|cx| {
                            let _ = handle.update(cx, |_, window, _| window.refresh());
                        });
                    }
                })
                .detach();
            }
        }
    }

    pub fn set_opacity_pct(&mut self, pct: u8, cx: &mut App) {
        self.opacity_pct = pct.clamp(30, 96);
        self.refresh_overlay_windows(cx);
    }

    // ---- Interview (Voice) actions ----

    pub fn navigate_turn(&mut self, delta: isize, cx: &mut App) {
        if self.turns.is_empty() {
            return;
        }
        let current = self.active_turn_idx.unwrap_or(self.turns.len() - 1) as isize;
        let next = (current + delta).clamp(0, (self.turns.len() - 1) as isize) as usize;
        self.active_turn_idx = Some(next);
        self.panel_scroll.set_offset(gpui::Point::default());
        self.refresh_overlay_windows(cx);
    }

    pub fn clear_history(&mut self, cx: &mut App) {
        self.turns.clear();
        self.active_turn_idx = None;
        self.live_heard.clear();
        self.live_reply.clear();
        self.sync_snapshot();
        self.refresh_overlay_windows(cx);
    }

    pub fn stop_session(&mut self, cx: &mut App) {
        if let Ok(mut rt) = self.runtime.lock() {
            rt.shutdown();
        }
        self.session_active = false;
        self.starting_session = false;
        self.listening_paused = false;
        self.audio_level = 0.0;
        self.speech_active = false;
        self.busy_transcribing = false;
        self.busy_replying = false;
        self.hide_panel();
        self.hide_bubble();
        self.set_ready_status();
        self.refresh_overlay_windows(cx);
    }

    pub fn shutdown_all(&mut self) {
        self.save_settings_now();
        if let Ok(mut rt) = self.runtime.lock() {
            rt.shutdown();
        }
    }

    pub fn set_silence_ms(&mut self, ms: u64) {
        self.silence_ms = ms;
        if let Ok(rt) = self.runtime.lock() {
            if let Some(cap) = &rt.loopback {
                cap.set_silence_ms(ms);
            }
        }
    }

    pub fn set_voice_gate(&mut self, gate: VoiceGate) {
        self.voice_gate = gate;
        if let Ok(rt) = self.runtime.lock() {
            if let Some(cap) = &rt.loopback {
                cap.set_voice_gate(gate);
            }
        }
    }

    pub fn toggle_listening(&mut self, cx: &mut App) {
        if !self.session_active {
            return;
        }
        self.listening_paused = !self.listening_paused;
        if let Ok(rt) = self.runtime.lock() {
            if let Some(cap) = &rt.loopback {
                cap.set_paused(self.listening_paused);
            }
        }
        self.set_ready_status();
        self.refresh_overlay_windows(cx);
    }

    pub fn force_flush_audio(&mut self) {
        if !self.session_active || self.listening_paused {
            return;
        }
        if let Ok(rt) = self.runtime.lock() {
            if let Some(cap) = &rt.loopback {
                cap.force_flush();
            }
        }
    }

    pub fn displayed_turn(&self) -> (String, String, Option<String>) {
        if self.busy_replying || (self.busy_transcribing && !self.live_heard.is_empty()) {
            let tag = if self.turns.is_empty() {
                None
            } else {
                Some(format!("LIVE · {}", self.turns.len() + 1))
            };
            return (self.live_heard.clone(), self.live_reply.clone(), tag);
        }

        if let Some(idx) = self.active_turn_idx {
            if let Some(turn) = self.turns.get(idx) {
                return (
                    turn.heard.clone(),
                    turn.reply.clone(),
                    Some(format!("{}/{}", idx + 1, self.turns.len())),
                );
            }
        }

        (self.live_heard.clone(), self.live_reply.clone(), None)
    }

    // ---- Assessment (Choice) actions ----

    pub fn sensitivity_thresholds(&self) -> (f64, f64) {
        let scale = SENSITIVITY_STEPS[self.watch_level];
        (WATCH_TRIGGER * scale, WATCH_MIN_MEAN * scale)
    }

    pub fn sensitivity_text(&self) -> String {
        let (trigger, _) = self.sensitivity_thresholds();
        format!(
            "Sensitivity {}/{} · answers at {:.1}% change · Ctrl+Shift+[ / ]",
            self.watch_level + 1,
            SENSITIVITY_STEPS.len(),
            trigger * 100.0
        )
    }

    pub fn refresh_sensitivity(&mut self) {
        self.sensitivity_info = self.sensitivity_text();
    }

    pub fn watch_status(&self, text: &str) -> String {
        format!(
            "{text} · sens {}/{}",
            self.watch_level + 1,
            SENSITIVITY_STEPS.len()
        )
    }

    pub fn set_watch_info(&mut self, text: impl Into<String>) {
        self.watch_info = text.into();
    }

    pub fn reset_watch(&mut self) {
        self.watch_baseline = None;
        self.watch_last = None;
        self.watch_until = Instant::now() + WATCH_SETTLE;
        self.watch_pending = false;
    }

    pub fn set_sensitivity(&mut self, level: isize) {
        let clamped = level.clamp(0, (SENSITIVITY_STEPS.len() - 1) as isize) as usize;
        if clamped == self.watch_level {
            return;
        }
        self.watch_level = clamped;
        self.reset_watch();
        self.refresh_sensitivity();
        let text = self.sensitivity_text();
        self.status = text.clone();
        self.status_kind = StatusKind::Ready;
        self.set_watch_info(text);
    }

    pub fn watch_changed(&mut self) {
        self.reset_watch();
        if self.watch_enabled && self.region.is_none() {
            self.status = "Select a screen area before watching.".to_string();
            self.status_kind = StatusKind::Warn;
        } else {
            self.set_ready_status();
        }
    }

    pub fn toggle_watch(&mut self) {
        self.watch_enabled = !self.watch_enabled;
        self.watch_changed();
    }

    pub fn overlay_rects(&self) -> Vec<(i32, i32, i32, i32)> {
        let mut rects = Vec::new();
        for (visible, hwnd) in [
            (self.panel_visible, self.panel_hwnd),
            (self.bubble_visible, self.bubble_hwnd),
        ] {
            if visible {
                if let Some(r) = window_rect(hwnd) {
                    rects.push(r);
                }
            }
        }
        rects
    }

    pub fn render_assessment_panel(
        &mut self,
        heading: impl Into<String>,
        description: impl Into<String>,
        answer: Option<Answer>,
    ) {
        let h = heading.into();
        self.assessment_heading = if h.is_empty() {
            "ANSWER".to_string()
        } else {
            h.to_uppercase()
        };
        self.assessment_description = description.into();
        self.assessment_answer = answer;
        self.panel_scroll.set_offset(gpui::Point::default());
    }

    pub fn open_assessment_overlay(&mut self, cx: &mut App) {
        if self.capturing_pending {
            return;
        }
        self.monitor = active_monitor_for_region(self.region);
        minimize_window(self.setup_hwnd);
        self.hide_bubble();
        let _ = self.show_panel(None, cx);
    }

    pub fn on_setup_restored(&mut self) {
        if self.app_mode == AppMode::Assessment
            && (self.bubble_visible || self.panel_visible)
            && !self.picker_open
        {
            self.hide_panel();
            self.hide_bubble();
        }
    }

    pub fn finish_region(&mut self, region: Option<CaptureRegion>, cx: &mut App) {
        self.picker_open = false;
        self.picker_window = None;
        self.picker_hwnd = 0;
        let Some(region) = region else {
            restore_window(self.setup_hwnd);
            self.status = "Area not changed.".to_string();
            self.status_kind = StatusKind::Ready;
            return;
        };
        self.region = Some(region);
        self.review_text = None;
        self.reset_watch();
        self.status = "Capture area ready".to_string();
        self.status_kind = StatusKind::Ready;
        self.monitor = active_monitor_for_region(self.region);
        self.hide_panel();
        let _ = self.show_bubble(cx);
    }

    pub fn handle_worker_output(&mut self, output: WorkerOutput, cx: &mut App) {
        match output {
            WorkerOutput::SttProgress(msg) => {
                self.stt_progress = msg.clone();
                self.status = msg;
                self.status_kind = StatusKind::Busy;
            }
            WorkerOutput::SttReady => {
                self.stt_installed = true;
                self.stt_downloading = false;
                self.starting_session = false;
                self.session_active = true;
                self.listening_paused = false;
                self.stt_progress = "Parakeet TDT 0.6B v3 INT8 running locally".to_string();
                self.monitor = active_monitor();
                self.hide_bubble();
                let _ = self.show_panel(None, cx);
                minimize_window(self.setup_hwnd);
                self.set_ready_status();
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::SttFailed(err) => {
                self.stt_downloading = false;
                self.starting_session = false;
                self.session_active = false;
                self.stt_progress = err.clone();
                self.status = err;
                self.status_kind = StatusKind::Error;
                restore_window(self.setup_hwnd);
            }
            WorkerOutput::AudioLevel(level) => {
                self.audio_level = level;
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::SpeechActive(active) => {
                self.speech_active = active;
                if active {
                    self.busy_transcribing = false;
                }
                self.set_ready_status();
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::Transcribing(turn_id) => {
                self.busy_transcribing = true;
                self.live_turn_id = turn_id;
                self.set_ready_status();
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::TranscriptReady { turn_id, heard } => {
                self.busy_transcribing = false;
                self.busy_replying = true;
                self.live_turn_id = turn_id;
                self.live_heard = heard;
                self.live_reply.clear();
                self.panel_scroll.set_offset(gpui::Point::default());
                if !self.panel_visible && self.session_active {
                    self.hide_bubble();
                    let _ = self.show_panel(None, cx);
                }
                self.set_ready_status();
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::ReplyChunk { turn_id, text } => {
                if self.live_turn_id == turn_id {
                    self.live_reply = text;
                    self.refresh_overlay_windows(cx);
                }
            }
            WorkerOutput::ReplyDone {
                turn_id,
                heard,
                reply,
            } => {
                self.busy_replying = false;
                if reply == "[LISTENING]" || reply.is_empty() {
                    if self.live_turn_id == turn_id {
                        self.live_reply.clear();
                    }
                    self.set_ready_status();
                    self.refresh_overlay_windows(cx);
                    return;
                }
                self.turns.push(ChatTurn {
                    heard: heard.clone(),
                    reply: reply.clone(),
                });
                if self.turns.len() > 30 {
                    self.turns.remove(0);
                }
                self.sync_snapshot();
                self.active_turn_idx = Some(self.turns.len() - 1);
                self.live_heard = heard;
                self.live_reply = reply;
                self.set_ready_status();
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::TurnIgnored { turn_id } => {
                if self.live_turn_id == turn_id {
                    self.live_reply.clear();
                }
                self.busy_transcribing = false;
                self.busy_replying = false;
                self.set_ready_status();
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::WorkerError(err) => {
                self.busy_transcribing = false;
                self.busy_replying = false;
                self.status = err.clone();
                self.status_kind = StatusKind::Error;
                self.live_reply = format!("Error: {err}");
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::ScrollFailed => {
                self.status = "Could not scroll the window under the pointer.".to_string();
                self.status_kind = StatusKind::Warn;
            }
            WorkerOutput::AssessmentError(err) => {
                self.assessment_busy = false;
                self.set_ready_status();
                self.render_assessment_panel("Could not answer", err, None);
                self.refresh_overlay_windows(cx);
            }
            WorkerOutput::AssessmentReview(result) => {
                self.assessment_busy = false;
                self.set_ready_status();
                let mut heading = "Answer";
                let mut description = result.error;
                if let Some(answer) = &result.answer {
                    heading = if answer.choices.is_empty() {
                        "Needs clarification"
                    } else {
                        "Answer"
                    };
                    description = answer.explanation.clone();
                } else if description.is_empty() {
                    heading = "Could not answer";
                }
                self.review_text = result.recognized_text;
                self.render_assessment_panel(heading, description, result.answer);
                self.refresh_overlay_windows(cx);
            }
        }
    }
}

pub fn schedule_settings_save(entity: &Entity<AppState>, cx: &mut App) {
    let seq = entity.update(cx, |s, _| {
        s.sync_snapshot();
        s.save_seq = s.save_seq.wrapping_add(1);
        s.save_seq
    });
    let st = entity.clone();
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_millis(600))
            .await;
        let _ = cx.update(|cx| {
            st.update(cx, |s, cx| {
                if s.save_seq == seq {
                    s.save_settings_now();
                    cx.notify();
                }
            });
        });
    })
    .detach();
}

pub fn start_session(entity: &Entity<AppState>, cx: &mut App) {
    let params = entity.update(cx, |s, cx| {
        if s.session_active || s.starting_session {
            return None;
        }
        let key = s.api_key.trim().to_string();
        if let Err(err) = validate_deepseek_key(&key) {
            s.status = err;
            s.status_kind = StatusKind::Error;
            cx.notify();
            return None;
        }
        s.save_settings_now();
        s.starting_session = true;
        s.stt_downloading = !s.stt_installed;
        s.status = if s.stt_installed {
            "Starting local Parakeet TDT v3 & audio capture…".to_string()
        } else {
            "Downloading local Parakeet TDT 0.6B v3 INT8…".to_string()
        };
        s.status_kind = StatusKind::Busy;
        cx.notify();

        let mic_id = if s.mic_device_id.trim().is_empty() {
            None
        } else {
            Some(s.mic_device_id.clone())
        };

        Some((
            s.audio_source,
            mic_id,
            s.voice_gate,
            s.silence_ms,
            s.worker_tx.clone(),
            s.runtime.clone(),
        ))
    });

    let Some((audio_source, mic_id, voice_gate, silence_ms, tx, runtime)) = params else {
        return;
    };

    thread::spawn(move || {
        let tx_prog = tx.clone();
        let paths = match ensure_parakeet_installed(|msg| {
            let _ = tx_prog.send_blocking(WorkerOutput::SttProgress(msg));
        }) {
            Ok(p) => p,
            Err(err) => {
                let _ = tx.send_blocking(WorkerOutput::SttFailed(err));
                return;
            }
        };

        let _ = tx.send_blocking(WorkerOutput::SttProgress(
            "Starting Parakeet TDT v3 local server…".to_string(),
        ));
        let server = match ParakeetServer::start(&paths) {
            Ok(srv) => Arc::new(srv),
            Err(err) => {
                let _ = tx.send_blocking(WorkerOutput::SttFailed(err));
                return;
            }
        };

        let (audio_tx, audio_rx) = async_channel::unbounded::<AudioEvent>();
        let loopback =
            LoopbackCapture::start(audio_source, mic_id, voice_gate, silence_ms, false, audio_tx);

        let (reply_queue, snapshot_arc) = {
            let mut rt = runtime.lock().unwrap();
            rt.shutdown();
            rt.server = Some(server.clone());
            rt.loopback = Some(loopback);
            (rt.reply_queue.clone(), rt.snapshot.clone())
        };

        let _ = tx.send_blocking(WorkerOutput::SttReady);

        let mut turn_counter: u64 = 1;
        while let Ok(ev) = audio_rx.recv_blocking() {
            match ev {
                AudioEvent::Level(lvl) => {
                    let _ = tx.send_blocking(WorkerOutput::AudioLevel(lvl));
                }
                AudioEvent::SpeechState(speaking) => {
                    let _ = tx.send_blocking(WorkerOutput::SpeechActive(speaking));
                }
                AudioEvent::Error(err) => {
                    let _ = tx.send_blocking(WorkerOutput::WorkerError(err));
                }
                AudioEvent::Utterance(samples) => {
                    let turn_id = turn_counter;
                    turn_counter += 1;
                    let srv = server.clone();
                    let tx_utt = tx.clone();
                    let q_lock = reply_queue.clone();
                    let snap_arc = snapshot_arc.clone();

                    thread::spawn(move || {
                        let _guard = q_lock.lock().unwrap();
                        let _ = tx_utt.send_blocking(WorkerOutput::Transcribing(turn_id));

                        let heard = match srv.transcribe(&samples) {
                            Ok(text) => text,
                            Err(err) => {
                                let _ = tx_utt.send_blocking(WorkerOutput::WorkerError(err));
                                return;
                            }
                        };

                        let clean_heard = heard.trim().to_string();
                        if clean_heard.chars().count() < 4 {
                            let _ = tx_utt.send_blocking(WorkerOutput::TurnIgnored { turn_id });
                            return;
                        }

                        let _ = tx_utt.send_blocking(WorkerOutput::TranscriptReady {
                            turn_id,
                            heard: clean_heard.clone(),
                        });

                        let snap = snap_arc.lock().unwrap().clone();
                        let tx_stream = tx_utt.clone();
                        match stream_reply(
                            &snap.api_key,
                            snap.profile,
                            snap.reply_length,
                            &snap.custom_context,
                            &snap.history,
                            &clean_heard,
                            |partial| {
                                let _ = tx_stream.send_blocking(WorkerOutput::ReplyChunk {
                                    turn_id,
                                    text: partial.to_string(),
                                });
                            },
                        ) {
                            Ok(final_reply) => {
                                let _ = tx_utt.send_blocking(WorkerOutput::ReplyDone {
                                    turn_id,
                                    heard: clean_heard,
                                    reply: final_reply,
                                });
                            }
                            Err(err) => {
                                let _ = tx_utt.send_blocking(WorkerOutput::WorkerError(err));
                            }
                        }
                    });
                }
            }
        }
    });
}

fn spawn_answer_worker(
    bmp: Vec<u8>,
    source: QuestionSource,
    api_key: String,
    tx: async_channel::Sender<WorkerOutput>,
) {
    thread::spawn(move || {
        let mut recognized: Option<String> = None;

        let outcome: Result<ReviewResult, AnswerError> = (|| match source {
            QuestionSource::Vision => {
                let hint = if tesseract_available() {
                    read_tesseract(&bmp).unwrap_or_default()
                } else {
                    String::new()
                };
                let (answer, cleaned) = vision_answer(&bmp, &hint, &api_key)?;
                recognized = Some(cleaned.clone());
                Ok(ReviewResult {
                    answer: Some(answer),
                    recognized_text: Some(cleaned),
                    error: String::new(),
                })
            }
            QuestionSource::Tesseract => {
                let text = collapse_whitespace(&read_tesseract(&bmp)?);
                if text.is_empty() {
                    return Err(AnswerError::new(
                        "Tesseract found no text. Zoom in or use Vision mode.",
                    ));
                }
                recognized = Some(text.clone());
                let answer = answer_question(&text, &api_key)?;
                Ok(ReviewResult {
                    answer: Some(answer),
                    recognized_text: Some(text),
                    error: String::new(),
                })
            }
        })();

        let result = match outcome {
            Ok(res) => res,
            Err(err) => ReviewResult {
                answer: None,
                recognized_text: recognized,
                error: err.to_string(),
            },
        };
        let _ = tx.send_blocking(WorkerOutput::AssessmentReview(result));
    });
}

pub fn open_assessment_panel(entity: &Entity<AppState>, cx: &mut App) {
    let should_auto = entity.update(cx, |s, cx| {
        if s.picker_open {
            return false;
        }
        s.monitor = active_monitor_for_region(s.region);
        s.hide_bubble();
        if (s.auto_answer || s.watch_pending) && !s.assessment_busy {
            s.watch_pending = false;
            true
        } else {
            if !s.capturing_pending {
                let _ = s.show_panel(None, cx);
            }
            false
        }
    });

    if should_auto {
        request_assessment_answer(entity, cx);
    }
}

pub fn request_assessment_answer(entity: &Entity<AppState>, cx: &mut App) {
    enum Action {
        Skip,
        ImmediateError(String),
        WaitAndCapture {
            region: CaptureRegion,
            foreground: isize,
            source: QuestionSource,
            api_key: String,
        },
    }

    let action = entity.update(cx, |s, cx| {
        if s.picker_open || s.assessment_busy {
            return Action::Skip;
        }
        s.watch_pending = false;
        s.monitor = active_monitor_for_region(s.region);
        s.hide_bubble();

        let api_key = s.api_key.trim().to_string();
        let source = s.question_source;

        let Some(region) = s.region else {
            return Action::ImmediateError("Select a screen area in Setup (F9) first.".to_string());
        };
        if s.setup_hwnd != 0 && !is_window_minimized(s.setup_hwnd) {
            return Action::ImmediateError(
                "Click Open Overlay in Setup (or press F9) so setup does not cover the question."
                    .to_string(),
            );
        }
        match monitor_rect(s.monitor, false) {
            Ok(bounds) => {
                if !(bounds.left <= region.left
                    && region.left < region.right
                    && region.right <= bounds.right
                    && bounds.top <= region.top
                    && region.top < region.bottom
                    && region.bottom <= bounds.bottom)
                {
                    return Action::ImmediateError(
                        "The display layout changed. Select the screen area again.".to_string(),
                    );
                }
            }
            Err(_) => {
                return Action::ImmediateError(
                    "The display layout changed. Select the screen area again.".to_string(),
                );
            }
        }

        if source == QuestionSource::Tesseract && !tesseract_available() {
            return Action::ImmediateError(
                "Tesseract is unavailable. Use Vision mode.".to_string(),
            );
        }
        if let Err(err) = validate_deepseek_key(&api_key) {
            return Action::ImmediateError(err);
        }

        s.hide_panel();
        s.assessment_busy = true;
        s.capturing_pending = true;
        s.review_text = None;
        s.status = "Reading question…".to_string();
        s.status_kind = StatusKind::Busy;
        cx.notify();

        Action::WaitAndCapture {
            region,
            foreground: get_foreground_window(),
            source,
            api_key,
        }
    });

    match action {
        Action::Skip => {}
        Action::ImmediateError(msg) => {
            entity.update(cx, |s, cx| {
                s.assessment_busy = false;
                s.render_assessment_panel("Could not answer", msg, None);
                let _ = s.show_panel(None, cx);
                cx.notify();
            });
        }
        Action::WaitAndCapture {
            region,
            foreground,
            source,
            api_key,
        } => {
            let state = entity.clone();
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(75))
                    .await;
                let _ = cx.update(|cx| {
                    let tx = state.read(cx).worker_tx.clone();
                    let capture_res = state.update(cx, |s, cx| {
                        s.capturing_pending = false;
                        let fg_matches = foreground != 0 && get_foreground_window() == foreground;
                        let overlay_blocking = s.picker_open
                            || (s.setup_hwnd != 0 && !is_window_minimized(s.setup_hwnd))
                            || is_window_visible(s.bubble_hwnd)
                            || is_window_visible(s.panel_hwnd);

                        let result = if !fg_matches {
                            Err(
                                "The active window changed. Return to the question and read it again."
                                    .to_string(),
                            )
                        } else if overlay_blocking {
                            Err(
                                "Overlay controls are still visible. Return to the question and read it again."
                                    .to_string(),
                            )
                        } else {
                            capture(region).map_err(|e| e.to_string())
                        };

                        if result.is_ok() {
                            s.render_assessment_panel("Reading question", "Working…", None);
                        }

                        let _ = s.show_panel(None, cx);
                        cx.notify();
                        result
                    });

                    match capture_res {
                        Ok(bmp) => {
                            spawn_answer_worker(bmp, source, api_key, tx);
                        }
                        Err(err) => {
                            let _ = tx.send_blocking(WorkerOutput::AssessmentError(err));
                        }
                    }
                });
            })
            .detach();
        }
    }
}

pub fn check_watch(entity: &Entity<AppState>, cx: &mut App) {
    let should_scan = entity.update(cx, |s, cx| {
        if s.app_mode != AppMode::Assessment || !s.watch_enabled {
            if !s.watch_info.is_empty() {
                s.set_watch_info("");
                s.refresh_overlay_windows(cx);
                cx.notify();
            }
            return false;
        }
        let Some(region) = s.region else {
            s.reset_watch();
            s.set_watch_info("Watch needs a selected screen area.");
            s.refresh_overlay_windows(cx);
            cx.notify();
            return false;
        };
        if s.setup_hwnd != 0 && !is_window_minimized(s.setup_hwnd) {
            s.watch_last = None;
            s.set_watch_info("Minimize Setup (Open Overlay) to start watching.");
            s.refresh_overlay_windows(cx);
            cx.notify();
            return false;
        }

        let now = Instant::now();
        let busy = s.assessment_busy || s.capturing_pending || s.picker_open;
        let Ok(grid) = sample(region, 64, 36, &s.overlay_rects()) else {
            s.set_watch_info("Watch could not read the capture area.");
            s.refresh_overlay_windows(cx);
            cx.notify();
            return false;
        };

        if pointer_held() {
            s.watch_baseline = Some(grid.clone());
            s.watch_last = Some(grid);
            s.watch_until = s.watch_until.max(now + WATCH_SETTLE);
            return false;
        }

        if busy {
            s.watch_until = s.watch_until.max(now + WATCH_SETTLE);
            s.watch_last = None;
            if let Some(baseline) = &s.watch_baseline {
                let (_, fraction) = change_score(&grid, baseline, WATCH_CELL_DELTA);
                if fraction <= WATCH_ABSORB {
                    s.watch_baseline = Some(grid);
                }
            }
            return false;
        }

        let motion = s
            .watch_last
            .as_ref()
            .is_some_and(|prev| change_score(&grid, prev, WATCH_CELL_DELTA).1 > WATCH_MOTION);
        s.watch_last = Some(grid.clone());

        if motion {
            s.watch_until = s.watch_until.max(now + WATCH_SETTLE);
            let msg = s.watch_status("Screen changed · waiting for it to settle…");
            s.set_watch_info(msg);
            s.refresh_overlay_windows(cx);
            cx.notify();
            return false;
        }

        if now < s.watch_until {
            return false;
        }

        let Some(baseline) = &s.watch_baseline else {
            s.watch_baseline = Some(grid);
            let msg = s.watch_status("Watching · baseline ready");
            s.set_watch_info(msg);
            s.refresh_overlay_windows(cx);
            cx.notify();
            return false;
        };

        let (trigger, min_mean) = s.sensitivity_thresholds();
        let (mean, fraction) = change_score(&grid, baseline, WATCH_CELL_DELTA);
        let msg = s.watch_status(&format!(
            "Watching · change {:.1}% (mean {mean:.1})",
            fraction * 100.0
        ));
        s.set_watch_info(msg);

        if fraction < trigger || mean < min_mean {
            s.refresh_overlay_windows(cx);
            cx.notify();
            return false;
        }

        s.watch_baseline = Some(grid);
        s.watch_until = now + WATCH_COOLDOWN;
        if s.panel_visible {
            let msg = s.watch_status("New question · scanning");
            s.set_watch_info(msg);
            s.refresh_overlay_windows(cx);
            cx.notify();
            return true;
        } else {
            s.watch_pending = true;
            let msg = s.watch_status("New question waiting · Ctrl+Shift+Space");
            s.set_watch_info(msg);
            s.refresh_overlay_windows(cx);
            cx.notify();
            return false;
        }
    });

    if should_scan {
        request_assessment_answer(entity, cx);
    }
}

pub fn dispatch_hotkey(entity: &Entity<AppState>, cmd: HotkeyCommand, cx: &mut App) {
    let mode = entity.read(cx).app_mode;
    match mode {
        AppMode::Interview => {
            entity.update(cx, |s, cx| {
                match cmd {
                    HotkeyCommand::TogglePanel => s.toggle_panel_or_bubble(cx),
                    HotkeyCommand::ToggleSetup => s.toggle_setup_window(),
                    HotkeyCommand::ScrollUp => s.scroll_panel(-1),
                    HotkeyCommand::ScrollDown => s.scroll_panel(1),
                    HotkeyCommand::ForceAnswer => s.force_flush_audio(),
                    HotkeyCommand::ToggleListen => s.toggle_listening(cx),
                    HotkeyCommand::PrevTurn => s.navigate_turn(-1, cx),
                    HotkeyCommand::NextTurn => s.navigate_turn(1, cx),
                    HotkeyCommand::Left
                    | HotkeyCommand::Up
                    | HotkeyCommand::Right
                    | HotkeyCommand::Down => s.nudge(cmd, cx),
                }
                cx.notify();
            });
        }
        AppMode::Assessment => match cmd {
            HotkeyCommand::TogglePanel => {
                let panel_vis = entity.read(cx).panel_visible;
                if panel_vis {
                    entity.update(cx, |s, cx| {
                        s.hide_panel();
                        let _ = s.show_bubble(cx);
                        cx.notify();
                    });
                } else {
                    open_assessment_panel(entity, cx);
                }
            }
            HotkeyCommand::ToggleSetup => {
                entity.update(cx, |s, cx| {
                    s.toggle_setup_window();
                    cx.notify();
                });
            }
            HotkeyCommand::ForceAnswer => {
                request_assessment_answer(entity, cx);
            }
            HotkeyCommand::ScrollUp => {
                entity.update(cx, |s, cx| {
                    s.scroll_assessment(-1);
                    cx.notify();
                });
            }
            HotkeyCommand::ScrollDown => {
                entity.update(cx, |s, cx| {
                    s.scroll_assessment(1);
                    cx.notify();
                });
            }
            HotkeyCommand::ToggleListen => {
                entity.update(cx, |s, cx| {
                    s.toggle_watch();
                    s.refresh_overlay_windows(cx);
                    cx.notify();
                });
            }
            HotkeyCommand::PrevTurn => {
                entity.update(cx, |s, cx| {
                    let next = s.watch_level as isize - 1;
                    s.set_sensitivity(next);
                    s.refresh_overlay_windows(cx);
                    cx.notify();
                });
            }
            HotkeyCommand::NextTurn => {
                entity.update(cx, |s, cx| {
                    let next = s.watch_level as isize + 1;
                    s.set_sensitivity(next);
                    s.refresh_overlay_windows(cx);
                    cx.notify();
                });
            }
            HotkeyCommand::Left
            | HotkeyCommand::Up
            | HotkeyCommand::Right
            | HotkeyCommand::Down => {
                entity.update(cx, |s, cx| {
                    s.nudge(cmd, cx);
                    cx.notify();
                });
            }
        },
    }
}

pub fn current_setup_monitor(state: &AppState) -> isize {
    if state.setup_hwnd != 0 {
        monitor_from_window(state.setup_hwnd)
    } else {
        active_monitor()
    }
}
