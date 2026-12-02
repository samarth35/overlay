//! Unified Obsidian Black & Frosted White Acrylic Glass setup & launcher window for Interview (Voice) and Assessment (Choice).

use crate::audio_loopback::{AudioSource, VoiceGate};
use crate::deepseek::{Profile, ReplyLength};
use crate::state::{
    current_setup_monitor, schedule_settings_save, start_session, AppMode, AppState,
    QuestionSource, StatusKind, SENSITIVITY_STEPS,
};
use crate::theme::{ThemeColors, ThemeMode};
use crate::ui::keycap;
use crate::ui::region_picker::RegionPickerView;
use crate::ui::text_input::{InputField, TextFieldInput};
use crate::win32_overlay::{
    hwnd_from_gpui_window, is_window_minimized, minimize_window, monitor_rect,
    set_capture_stealth, show_topmost_fullscreen,
};
use gpui::{
    div, prelude::*, px, size, Bounds, Context, Entity, MouseButton, Render, Window,
    WindowBackgroundAppearance, WindowBounds, WindowControlArea, WindowKind, WindowOptions,
};

pub struct SetupView {
    state: Entity<AppState>,
    api_key_input: Entity<TextFieldInput>,
    context_input: Entity<TextFieldInput>,
}

impl SetupView {
    pub fn new(
        state: Entity<AppState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let api_key_input = cx.new(|cx| TextFieldInput::new(InputField::ApiKey, state.clone(), cx));
        let context_input = cx.new(|cx| TextFieldInput::new(InputField::Context, state.clone(), cx));
        cx.observe(&state, |_, _, cx| cx.notify()).detach();

        let state_for_act = state.clone();
        cx.observe_window_activation(window, move |_, window, cx| {
            if !window.is_window_active() {
                return;
            }
            state_for_act.update(cx, |s, cx| {
                if s.setup_hwnd != 0 && !is_window_minimized(s.setup_hwnd) && !s.picker_open {
                    s.on_setup_restored();
                    cx.notify();
                }
            });
        })
        .detach();

        Self {
            state,
            api_key_input,
            context_input,
        }
    }

    fn choose_region(&mut self, cx: &mut Context<Self>) {
        let (busy, picker_open, stealth_enabled, monitor) = {
            let s = self.state.read(cx);
            (
                s.assessment_busy,
                s.picker_open,
                s.stealth_enabled,
                current_setup_monitor(s),
            )
        };
        if busy || picker_open {
            return;
        }
        let Ok(bounds) = monitor_rect(monitor, false) else {
            self.state.update(cx, |s, cx| {
                s.status = "Could not open the area selector.".to_string();
                s.status_kind = StatusKind::Error;
                cx.notify();
            });
            return;
        };

        self.state.update(cx, |s, cx| {
            s.hide_bubble();
            s.hide_panel();
            s.picker_open = true;
            minimize_window(s.setup_hwnd);
            cx.notify();
        });

        let state_for_picker = self.state.clone();
        let options = WindowOptions {
            kind: WindowKind::PopUp,
            window_background: WindowBackgroundAppearance::Transparent,
            titlebar: None,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            focus: true,
            show: true,
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                gpui::point(px(0.0), px(0.0)),
                size(px(800.0), px(600.0)),
            ))),
            ..Default::default()
        };

        let opened = cx.open_window(options, |window, cx| {
            if let Some(hwnd) = hwnd_from_gpui_window(window) {
                set_capture_stealth(hwnd, stealth_enabled);
                let _ = show_topmost_fullscreen(hwnd, bounds);
                state_for_picker.update(cx, |s, _| {
                    s.picker_hwnd = hwnd;
                });
            }
            cx.new(|cx| RegionPickerView::new(state_for_picker.clone(), bounds, window, cx))
        });

        match opened {
            Ok(handle) => {
                self.state.update(cx, |s, _| {
                    s.picker_window = Some(handle.into());
                });
            }
            Err(_) => {
                self.state.update(cx, |s, cx| {
                    s.finish_region(None, cx);
                    s.status = "Could not open the area selector.".to_string();
                    s.status_kind = StatusKind::Error;
                    cx.notify();
                });
            }
        }
    }
}

fn segment_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    active: bool,
    c: ThemeColors,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .py(px(7.5))
        .px(px(6.0))
        .rounded(px(9.0))
        .bg(if active { c.accent } else { c.bg_glass })
        .hover(|st| {
            if active {
                st.bg(c.accent_hover)
            } else {
                st.bg(c.bg_glass_hover)
            }
        })
        .border_1()
        .border_color(if active { c.accent } else { c.border_glass })
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(if active {
            c.text_on_accent
        } else {
            c.text_primary
        })
        .child(label.into())
}

fn switch_row(
    id: &'static str,
    label: &'static str,
    shortcut_hint: Option<&'static str>,
    enabled: bool,
    c: ThemeColors,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .px(px(12.0))
        .py(px(9.0))
        .rounded(px(10.0))
        .bg(if enabled {
            c.bg_glass_active
        } else {
            c.bg_glass
        })
        .hover(|st| st.bg(c.bg_glass_hover))
        .border_1()
        .border_color(if enabled {
            c.border_accent
        } else {
            c.border_glass
        })
        .cursor_pointer()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .text_size(px(12.0))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(c.text_primary)
                        .child(label),
                )
                .when_some(shortcut_hint, |el, hint| el.child(keycap(hint, c))),
        )
        .child(
            div()
                .w(px(36.0))
                .h(px(20.0))
                .rounded(px(10.0))
                .p(px(2.0))
                .bg(if enabled { c.accent } else { c.bg_inset })
                .border_1()
                .border_color(if enabled { c.accent } else { c.border_strong })
                .flex()
                .items_center()
                .when(enabled, |el| el.justify_end())
                .child(
                    div()
                        .size(px(14.0))
                        .rounded(px(7.0))
                        .bg(if enabled {
                            c.text_on_accent
                        } else {
                            c.text_muted
                        }),
                ),
        )
}

fn section_label(label: &'static str, c: ThemeColors) -> gpui::Div {
    div()
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::BOLD)
        .text_color(c.text_muted)
        .child(label)
}

impl Render for SetupView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let c = ThemeColors::for_mode(s.theme);
        let app_mode = s.app_mode;

        // Shared preferences
        let opacity_pct = s.opacity_pct;
        let font_size = s.font_size;
        let theme = s.theme;
        let stealth_enabled = s.stealth_enabled;
        let status = s.status.clone();
        let status_kind = s.status_kind;
        let setup_hwnd = s.setup_hwnd;

        // Interview fields
        let profile = s.profile;
        let reply_length = s.reply_length;
        let audio_source = s.audio_source;
        let mic_device_id = s.mic_device_id.clone();
        let available_mics = s.available_mics.clone();
        let selected_mic_label = s.selected_mic_label();
        let voice_gate = s.voice_gate;
        let show_heard = s.show_heard;
        let silence_ms = s.silence_ms;
        let session_active = s.session_active;
        let starting_session = s.starting_session;
        let listening_paused = s.listening_paused;
        let stt_installed = s.stt_installed;
        let stt_progress = s.stt_progress.clone();
        let turn_count = s.turns.len();
        let audio_level = s.audio_level;
        let speech_active = s.speech_active;

        // Assessment fields
        let question_source = s.question_source;
        let region = s.region;
        let auto_answer = s.auto_answer;
        let watch_enabled = s.watch_enabled;
        let watch_level = s.watch_level;
        let watch_info = s.watch_info.clone();
        let sensitivity_info = s.sensitivity_info.clone();
        let assessment_busy = s.assessment_busy;

        let status_dot = match status_kind {
            StatusKind::Ready => c.status_ok,
            StatusKind::Busy => c.status_busy,
            StatusKind::Warn => c.status_warn,
            StatusKind::Error => c.status_err,
        };

        let meter_pct = (audio_level * 100.0).clamp(2.0, 100.0);
        let show_mic_picker = matches!(
            audio_source,
            AudioSource::DevicePlusMic | AudioSource::MicOnly
        );

        let shared_body = div()
            .id("setup-scroll")
            .w_full()
            .min_w_0()
            .flex_1()
            .overflow_y_scroll()
            .px(px(20.0))
            .py(px(14.0))
            .flex()
            .flex_col()
            .gap(px(13.0))
            // 1. Primary Launcher Mode Selector (Interview vs Assessment)
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(section_label("CHOOSE ASSISTANT MODE", c))
                    .child(
                        div().w_full().flex().gap(px(8.0)).children(
                            [
                                (
                                    "mode-interview",
                                    AppMode::Interview,
                                    "Interview (Voice)",
                                    "Live audio -> Parakeet + Flash",
                                ),
                                (
                                    "mode-assessment",
                                    AppMode::Assessment,
                                    "Assessment (Choice)",
                                    "Screen capture -> MCQ Solver",
                                ),
                            ]
                            .into_iter()
                            .map(|(id, m, title, sub)| {
                                let active = app_mode == m;
                                div()
                                    .id(id)
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(12.0))
                                    .py(px(9.0))
                                    .rounded(px(10.0))
                                    .bg(if active { c.accent } else { c.bg_glass })
                                    .hover(|st| {
                                        if active {
                                            st.bg(c.accent_hover)
                                        } else {
                                            st.bg(c.bg_glass_hover)
                                        }
                                    })
                                    .border_1()
                                    .border_color(if active { c.accent } else { c.border_glass })
                                    .cursor_pointer()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.state.update(cx, |s, cx| {
                                                s.set_app_mode(m, cx);
                                                cx.notify();
                                            });
                                            schedule_settings_save(&this.state, cx);
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(if active {
                                                c.text_on_accent
                                            } else {
                                                c.text_primary
                                            })
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(if active {
                                                c.text_on_accent
                                            } else {
                                                c.text_muted
                                            })
                                            .child(sub),
                                    )
                            }),
                        ),
                    ),
            )
            // 2. Shared DeepSeek API Key
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .child(section_label("DEEPSEEK API KEY  ·  DPAPI ENCRYPTED", c))
                    .child(self.api_key_input.clone()),
            );

        // 3. Mode-Specific Section
        let mode_body = match app_mode {
            AppMode::Interview => shared_body
                // Audio Source (Device Only vs Device + Mic vs Mic Only)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_label("AUDIO SOURCE", c))
                        .child(
                            div().w_full().flex().gap(px(7.0)).children(
                                [
                                    ("src-dev", AudioSource::DeviceOnly),
                                    ("src-both", AudioSource::DevicePlusMic),
                                    ("src-mic", AudioSource::MicOnly),
                                ]
                                .into_iter()
                                .map(|(id, src)| {
                                    segment_button(id, src.label(), audio_source == src, c)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.state.update(cx, |s, cx| {
                                                    s.audio_source = src;
                                                    if s.available_mics.is_empty() {
                                                        s.refresh_microphones();
                                                    }
                                                    if s.session_active {
                                                        s.status = "Stop & Start Session to switch audio input.".to_string();
                                                        s.status_kind = StatusKind::Warn;
                                                    }
                                                    cx.notify();
                                                });
                                                schedule_settings_save(&this.state, cx);
                                            }),
                                        )
                                }),
                            ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(px(11.0))
                                .text_color(c.text_muted)
                                .child(audio_source.description()),
                        ),
                )
                // Microphone Picker (visible when Device + Mic or Mic Only)
                .when(show_mic_picker, |el| {
                    let mut mic_rows = Vec::new();
                    mic_rows.push((String::new(), "System Default Microphone".to_string()));
                    for dev in &available_mics {
                        mic_rows.push((dev.id.clone(), dev.name.clone()));
                    }

                    el.child(
                        div()
                            .w_full()
                            .min_w_0()
                            .p(px(10.0))
                            .rounded(px(10.0))
                            .bg(c.bg_glass)
                            .border_1()
                            .border_color(c.border_glass)
                            .flex()
                            .flex_col()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(section_label("SELECT MICROPHONE", c))
                                    .child(
                                        div()
                                            .id("refresh-mics-btn")
                                            .px(px(8.0))
                                            .py(px(2.5))
                                            .rounded(px(6.0))
                                            .bg(c.bg_pill)
                                            .hover(|st| st.bg(c.bg_glass_hover))
                                            .cursor_pointer()
                                            .text_size(px(10.5))
                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                            .text_color(c.text_secondary)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.state.update(cx, |s, cx| {
                                                        s.refresh_microphones();
                                                        cx.notify();
                                                    });
                                                }),
                                            )
                                            .child("Refresh"),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(c.accent)
                                    .child(format!("Using: {selected_mic_label}")),
                            )
                            .child(
                                div().w_full().flex().flex_col().gap(px(4.0)).children(
                                    mic_rows.into_iter().enumerate().map(|(idx, (id, name))| {
                                        let active = mic_device_id == id;
                                        div()
                                            .id(("mic-opt", idx))
                                            .w_full()
                                            .min_w_0()
                                            .px(px(10.0))
                                            .py(px(6.0))
                                            .rounded(px(8.0))
                                            .bg(if active {
                                                c.bg_glass_active
                                            } else {
                                                c.bg_inset
                                            })
                                            .hover(|st| st.bg(c.bg_glass_hover))
                                            .border_1()
                                            .border_color(if active {
                                                c.border_accent
                                            } else {
                                                c.border_glass
                                            })
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.0))
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    let chosen = id.clone();
                                                    this.state.update(cx, |s, cx| {
                                                        s.mic_device_id = chosen.clone();
                                                        if s.session_active {
                                                            s.status = "Stop & Start Session to apply microphone change.".to_string();
                                                            s.status_kind = StatusKind::Warn;
                                                        }
                                                        cx.notify();
                                                    });
                                                    schedule_settings_save(&this.state, cx);
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .size(px(6.0))
                                                    .rounded(px(3.0))
                                                    .flex_none()
                                                    .bg(if active { c.accent } else { c.text_subtle }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_size(px(11.0))
                                                    .text_color(if active {
                                                        c.text_primary
                                                    } else {
                                                        c.text_secondary
                                                    })
                                                    .child(name),
                                            )
                                    }),
                                ),
                            ),
                    )
                })
                // Teleprompter Mode selector
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_label("TELEPROMPTER MODE", c))
                        .child(
                            div().w_full().flex().gap(px(6.0)).children(
                                [
                                    ("prof-int", Profile::Interview),
                                    ("prof-tech", Profile::Technical),
                                    ("prof-meet", Profile::Meeting),
                                    ("prof-gen", Profile::General),
                                ]
                                .into_iter()
                                .map(|(id, p)| {
                                    segment_button(id, p.label(), profile == p, c).on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.state.update(cx, |s, cx| {
                                                s.profile = p;
                                                s.sync_snapshot();
                                                cx.notify();
                                            });
                                            schedule_settings_save(&this.state, cx);
                                        }),
                                    )
                                }),
                            ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(px(11.0))
                                .text_color(c.text_muted)
                                .child(profile.description()),
                        ),
                )
                // Reply Length + Voice Gate + Pause Trigger
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_label("REPLY LENGTH", c))
                        .child(
                            div().w_full().flex().gap(px(6.0)).children(
                                [
                                    ("len-short", ReplyLength::Short),
                                    ("len-norm", ReplyLength::Normal),
                                    ("len-det", ReplyLength::Detailed),
                                ]
                                .into_iter()
                                .map(|(id, rl)| {
                                    segment_button(id, rl.label(), reply_length == rl, c)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.state.update(cx, |s, cx| {
                                                    s.reply_length = rl;
                                                    s.sync_snapshot();
                                                    cx.notify();
                                                });
                                                schedule_settings_save(&this.state, cx);
                                            }),
                                        )
                                }),
                            ),
                        ),
                )
                // Custom Context
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_label("YOUR CONTEXT / RESUME HINTS", c))
                        .child(self.context_input.clone()),
                )
                // Voice Gate + Speech End Pause
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(section_label("VOICE GATE", c))
                                .child(
                                    div().flex().gap(px(5.0)).children(
                                        [
                                            ("vg-low", VoiceGate::Low),
                                            ("vg-norm", VoiceGate::Normal),
                                            ("vg-str", VoiceGate::Strict),
                                        ]
                                        .into_iter()
                                        .map(|(id, vg)| {
                                            segment_button(id, vg.label(), voice_gate == vg, c)
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.state.update(cx, |s, cx| {
                                                            s.set_voice_gate(vg);
                                                            cx.notify();
                                                        });
                                                        schedule_settings_save(&this.state, cx);
                                                    }),
                                                )
                                        }),
                                    ),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(6.0))
                                .child(section_label("PAUSE TRIGGER", c))
                                .child(
                                    div().flex().gap(px(5.0)).children(
                                        [
                                            ("sil-700", "0.7s", 700u64),
                                            ("sil-1000", "1.0s", 1000u64),
                                            ("sil-1400", "1.4s", 1400u64),
                                        ]
                                        .into_iter()
                                        .map(|(id, label, ms)| {
                                            segment_button(id, label, silence_ms == ms, c)
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(move |this, _, _, cx| {
                                                        this.state.update(cx, |s, cx| {
                                                            s.set_silence_ms(ms);
                                                            cx.notify();
                                                        });
                                                        schedule_settings_save(&this.state, cx);
                                                    }),
                                                )
                                        }),
                                    ),
                                ),
                        ),
                )
                .child(
                    switch_row(
                        "opt-show-heard",
                        "Show \"Heard\" transcript in overlay",
                        None,
                        show_heard,
                        c,
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.state.update(cx, |s, cx| {
                                s.show_heard = !s.show_heard;
                                s.refresh_overlay_windows(cx);
                                cx.notify();
                            });
                            schedule_settings_save(&this.state, cx);
                        }),
                    ),
                )
                // Local STT & Live Audio card
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .p(px(12.0))
                        .rounded(px(12.0))
                        .bg(c.bg_glass)
                        .border_1()
                        .border_color(if speech_active {
                            c.border_accent
                        } else {
                            c.border_glass
                        })
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::BOLD)
                                        .text_color(c.text_primary)
                                        .child("LOCAL STT · PARAKEET TDT 0.6B V3"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .when(turn_count > 0, |el| {
                                            el.child(
                                                div()
                                                    .id("clear-history-btn")
                                                    .px(px(8.0))
                                                    .py(px(2.5))
                                                    .rounded(px(999.0))
                                                    .bg(c.bg_pill)
                                                    .hover(|st| st.bg(c.danger_hover))
                                                    .cursor_pointer()
                                                    .text_size(px(10.0))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(c.text_secondary)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(|this, _, _, cx| {
                                                            this.state.update(cx, |s, cx| {
                                                                s.clear_history(cx);
                                                                cx.notify();
                                                            });
                                                        }),
                                                    )
                                                    .child(format!("Clear ({turn_count})")),
                                            )
                                        })
                                        .child(
                                            div()
                                                .px(px(8.0))
                                                .py(px(2.5))
                                                .rounded(px(999.0))
                                                .bg(if stt_installed {
                                                    c.accent_soft
                                                } else {
                                                    c.bg_pill
                                                })
                                                .text_size(px(10.0))
                                                .font_weight(gpui::FontWeight::BOLD)
                                                .text_color(if stt_installed {
                                                    c.accent
                                                } else {
                                                    c.text_muted
                                                })
                                                .child(if stt_installed {
                                                    "INSTALLED"
                                                } else {
                                                    "AUTO-INSTALL"
                                                }),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(px(11.0))
                                .text_color(c.text_muted)
                                .child(stt_progress),
                        )
                        .child(
                            div()
                                .w_full()
                                .h(px(6.0))
                                .rounded(px(3.0))
                                .bg(c.bg_inset)
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(meter_pct / 100.0))
                                        .rounded(px(3.0))
                                        .bg(if speech_active {
                                            c.status_busy
                                        } else {
                                            c.accent
                                        }),
                                ),
                        ),
                ),

            AppMode::Assessment => shared_body
                // Assessment Capture Source (Vision vs Tesseract)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_label("ASSESSMENT ENGINE", c))
                        .child(
                            div().w_full().flex().gap(px(8.0)).children(
                                [
                                    ("qsrc-vis", QuestionSource::Vision),
                                    ("qsrc-tess", QuestionSource::Tesseract),
                                ]
                                .into_iter()
                                .map(|(id, src)| {
                                    segment_button(id, src.label(), question_source == src, c)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.state.update(cx, |s, cx| {
                                                    s.question_source = src;
                                                    s.set_ready_status();
                                                    cx.notify();
                                                });
                                                schedule_settings_save(&this.state, cx);
                                            }),
                                        )
                                }),
                            ),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_size(px(11.0))
                                .text_color(c.text_muted)
                                .child(question_source.description()),
                        ),
                )
                // Select Screen Area row
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .child(section_label("QUESTION CAPTURE AREA", c))
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    div()
                                        .id("select-area-btn")
                                        .px(px(13.0))
                                        .py(px(8.0))
                                        .rounded(px(9.0))
                                        .bg(c.bg_glass_hover)
                                        .hover(|st| st.bg(c.accent_soft))
                                        .border_1()
                                        .border_color(c.border_accent)
                                        .cursor_pointer()
                                        .text_size(px(12.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(c.accent)
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.choose_region(cx);
                                            }),
                                        )
                                        .child("Select screen area"),
                                )
                                .child(match region {
                                    Some(r) => div()
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(999.0))
                                        .bg(c.accent_soft)
                                        .border_1()
                                        .border_color(c.border_accent)
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(c.accent)
                                        .child(format!("{} × {} px", r.width(), r.height())),
                                    None => div()
                                        .px(px(10.0))
                                        .py(px(5.0))
                                        .rounded(px(999.0))
                                        .bg(c.bg_pill)
                                        .border_1()
                                        .border_color(c.border_glass)
                                        .text_size(px(11.0))
                                        .text_color(c.text_muted)
                                        .child("No area selected"),
                                }),
                        ),
                )
                // Assessment Auto-Answer & Watch
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(7.0))
                        .child(
                            switch_row(
                                "opt-auto-answer",
                                "Answer when overlay opens",
                                None,
                                auto_answer,
                                c,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.state.update(cx, |s, cx| {
                                        s.auto_answer = !s.auto_answer;
                                        cx.notify();
                                    });
                                    schedule_settings_save(&this.state, cx);
                                }),
                            ),
                        )
                        .child(
                            switch_row(
                                "opt-watch",
                                "Watch area for new questions",
                                Some("F10"),
                                watch_enabled,
                                c,
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.state.update(cx, |s, cx| {
                                        s.toggle_watch();
                                        s.refresh_overlay_windows(cx);
                                        cx.notify();
                                    });
                                }),
                            ),
                        )
                        // Sensitivity Glass Card
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px(px(12.0))
                                .py(px(10.0))
                                .rounded(px(10.0))
                                .bg(c.bg_glass)
                                .border_1()
                                .border_color(c.border_glass)
                                .flex()
                                .flex_col()
                                .gap(px(7.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.0))
                                        .child(
                                            div()
                                                .flex_1()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .children((0..SENSITIVITY_STEPS.len()).map(|i| {
                                                    let active = i <= watch_level;
                                                    div()
                                                        .id(("sens-bar", i))
                                                        .flex_1()
                                                        .h(px(6.0))
                                                        .rounded(px(3.0))
                                                        .bg(if active {
                                                            c.accent
                                                        } else {
                                                            c.bg_pill
                                                        })
                                                        .cursor_pointer()
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(move |this, _, _, cx| {
                                                                this.state.update(cx, |s, cx| {
                                                                    s.set_sensitivity(i as isize);
                                                                    s.refresh_overlay_windows(cx);
                                                                    cx.notify();
                                                                });
                                                                schedule_settings_save(
                                                                    &this.state,
                                                                    cx,
                                                                );
                                                            }),
                                                        )
                                                })),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(4.0))
                                                .child(
                                                    div()
                                                        .id("sens-minus")
                                                        .px(px(7.0))
                                                        .py(px(1.5))
                                                        .rounded(px(6.0))
                                                        .bg(c.bg_pill)
                                                        .hover(|st| st.bg(c.bg_glass_hover))
                                                        .cursor_pointer()
                                                        .text_size(px(11.5))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(c.text_primary)
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.state.update(cx, |s, cx| {
                                                                    let next =
                                                                        s.watch_level as isize - 1;
                                                                    s.set_sensitivity(next);
                                                                    s.refresh_overlay_windows(cx);
                                                                    cx.notify();
                                                                });
                                                                schedule_settings_save(
                                                                    &this.state,
                                                                    cx,
                                                                );
                                                            }),
                                                        )
                                                        .child("−"),
                                                )
                                                .child(
                                                    div()
                                                        .id("sens-plus")
                                                        .px(px(7.0))
                                                        .py(px(1.5))
                                                        .rounded(px(6.0))
                                                        .bg(c.bg_pill)
                                                        .hover(|st| st.bg(c.bg_glass_hover))
                                                        .cursor_pointer()
                                                        .text_size(px(11.5))
                                                        .font_weight(gpui::FontWeight::BOLD)
                                                        .text_color(c.text_primary)
                                                        .on_mouse_down(
                                                            MouseButton::Left,
                                                            cx.listener(|this, _, _, cx| {
                                                                this.state.update(cx, |s, cx| {
                                                                    let next =
                                                                        s.watch_level as isize + 1;
                                                                    s.set_sensitivity(next);
                                                                    s.refresh_overlay_windows(cx);
                                                                    cx.notify();
                                                                });
                                                                schedule_settings_save(
                                                                    &this.state,
                                                                    cx,
                                                                );
                                                            }),
                                                        )
                                                        .child("+"),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_size(px(11.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(c.text_primary)
                                        .child(sensitivity_info),
                                )
                                .when(!watch_info.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_size(px(11.0))
                                            .text_color(c.text_muted)
                                            .child(watch_info),
                                    )
                                }),
                        ),
                ),
        };

        // 4. Shared Overlay Appearance & Stealth Options (IDENTICAL for BOTH Interview & Assessment)
        let full_body = mode_body
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .pt(px(4.0))
                    .border_t_1()
                    .border_color(c.border_glass)
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(section_label("SHARED OVERLAY PREFERENCES  (BOTH MODES)", c))
                    // Opacity
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(section_label("PANEL OPACITY", c))
                            .child(
                                div().w_full().flex().gap(px(6.0)).children(
                                    [
                                        ("op-35", "35% Ghost", 35u8),
                                        ("op-55", "55% Glass", 55u8),
                                        ("op-78", "78% Balanced", 78u8),
                                        ("op-94", "94% Solid", 94u8),
                                    ]
                                    .into_iter()
                                    .map(|(id, label, pct)| {
                                        segment_button(id, label, opacity_pct == pct, c)
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(move |this, _, _, cx| {
                                                    this.state.update(cx, |s, cx| {
                                                        s.set_opacity_pct(pct, cx);
                                                        cx.notify();
                                                    });
                                                    schedule_settings_save(&this.state, cx);
                                                }),
                                            )
                                    }),
                                ),
                            ),
                    )
                    // Text Size + Theme side-by-side
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(section_label("TEXT SIZE", c))
                                    .child(
                                        div().flex().gap(px(5.0)).children(
                                            [
                                                ("fs-15", "S", 15u8),
                                                ("fs-18", "M", 18u8),
                                                ("fs-22", "L", 22u8),
                                            ]
                                            .into_iter()
                                            .map(|(id, lbl, sz)| {
                                                segment_button(id, lbl, font_size == sz, c)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.state.update(cx, |s, cx| {
                                                                s.font_size = sz;
                                                                s.refresh_overlay_windows(cx);
                                                                cx.notify();
                                                            });
                                                            schedule_settings_save(
                                                                &this.state,
                                                                cx,
                                                            );
                                                        }),
                                                    )
                                            }),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.0))
                                    .child(section_label("THEME", c))
                                    .child(
                                        div().flex().gap(px(5.0)).children(
                                            [
                                                ("theme-dark", "Dark", ThemeMode::Dark),
                                                ("theme-light", "White", ThemeMode::Light),
                                            ]
                                            .into_iter()
                                            .map(|(id, lbl, t)| {
                                                segment_button(id, lbl, theme == t, c)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        cx.listener(move |this, _, _, cx| {
                                                            this.state.update(cx, |s, cx| {
                                                                s.theme = t;
                                                                s.refresh_overlay_windows(cx);
                                                                cx.notify();
                                                            });
                                                        }),
                                                    )
                                            }),
                                        ),
                                    ),
                            ),
                    )
                    // Screen Share Stealth (identical across both modes)
                    .child(
                        switch_row(
                            "opt-stealth",
                            "Hide overlay from screen sharing",
                            None,
                            stealth_enabled,
                            c,
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.state.update(cx, |s, cx| {
                                    s.stealth_enabled = !s.stealth_enabled;
                                    s.apply_stealth();
                                    cx.notify();
                                });
                            }),
                        ),
                    ),
            );

        div()
            .size_full()
            .min_w_0()
            .bg(c.bg_window)
            .border_1()
            .border_color(c.border_glass)
            .flex()
            .flex_col()
            // Custom Integrated Frosted Glass Titlebar
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(20.0))
                    .pt(px(15.0))
                    .pb(px(12.0))
                    .bg(c.bg_header)
                    .border_b_1()
                    .border_color(c.border_glass)
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .window_control_area(WindowControlArea::Drag)
                                    .flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .child(
                                        div()
                                            .text_size(px(18.0))
                                            .font_weight(gpui::FontWeight::BOLD)
                                            .text_color(c.text_primary)
                                            .child("Interview & Assessment Overlay"),
                                    )
                                    .child(
                                        div()
                                            .px(px(7.0))
                                            .py(px(2.0))
                                            .rounded(px(6.0))
                                            .bg(c.accent)
                                            .text_size(px(9.5))
                                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                            .text_color(c.text_on_accent)
                                            .child("voice + choice"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(
                                        div()
                                            .id("win-min")
                                            .size(px(28.0))
                                            .rounded(px(7.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|st| st.bg(c.bg_glass_hover))
                                            .cursor_pointer()
                                            .text_size(px(13.0))
                                            .text_color(c.text_muted)
                                            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                                                minimize_window(setup_hwnd);
                                            })
                                            .child("—"),
                                    )
                                    .child(
                                        div()
                                            .id("win-close")
                                            .size(px(28.0))
                                            .rounded(px(7.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .hover(|st| st.bg(c.danger_hover))
                                            .cursor_pointer()
                                            .text_size(px(13.0))
                                            .text_color(c.text_muted)
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.quit();
                                            })
                                            .child("✕"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(c.text_muted)
                            .child(match app_mode {
                                AppMode::Interview => {
                                    "Interview Mode · WASAPI Audio -> Local Parakeet -> DeepSeek Flash"
                                }
                                AppMode::Assessment => {
                                    "Assessment Mode · Screen Capture -> DeepSeek Vision / OCR"
                                }
                            }),
                    ),
            )
            // Scrollable main body
            .child(full_body)
            // Sticky Frosted Glass Footer
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(20.0))
                    .py(px(12.0))
                    .bg(c.bg_header)
                    .border_t_1()
                    .border_color(c.border_glass)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .items_center()
                                    .gap(px(7.0))
                                    .child(div().size(px(7.0)).rounded(px(3.5)).bg(status_dot))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_size(px(11.0))
                                            .text_color(c.text_secondary)
                                            .child(status),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_size(px(10.0))
                                    .text_color(c.text_subtle)
                                    .child(match app_mode {
                                        AppMode::Interview => {
                                            "Ctrl+Shift+Space panel · F8 now · F9 setup · F10 pause"
                                        }
                                        AppMode::Assessment => {
                                            "Ctrl+Shift+Space panel · F8 answer · F9 setup · F10 watch"
                                        }
                                    }),
                            ),
                    )
                    .when(app_mode == AppMode::Interview && session_active, |el| {
                        el.child(
                            div()
                                .id("pause-btn")
                                .px(px(11.0))
                                .py(px(9.0))
                                .rounded(px(10.0))
                                .bg(c.bg_pill)
                                .hover(|st| st.bg(c.bg_glass_hover))
                                .cursor_pointer()
                                .text_size(px(12.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(c.text_primary)
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.state.update(cx, |s, cx| {
                                            s.toggle_listening(cx);
                                            cx.notify();
                                        });
                                    }),
                                )
                                .child(if listening_paused { "Resume" } else { "Pause" }),
                        )
                    })
                    .child(match app_mode {
                        AppMode::Interview => div()
                            .id("session-cta-btn")
                            .px(px(15.0))
                            .py(px(9.0))
                            .rounded(px(10.0))
                            .bg(if starting_session {
                                c.bg_pill
                            } else if session_active {
                                c.danger_hover
                            } else {
                                c.accent
                            })
                            .hover(|st| {
                                if starting_session {
                                    st
                                } else if session_active {
                                    st.bg(c.danger_hover)
                                } else {
                                    st.bg(c.accent_hover)
                                }
                            })
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if starting_session {
                                c.text_muted
                            } else if session_active {
                                c.text_primary
                            } else {
                                c.text_on_accent
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    let (active, starting) = {
                                        let s = this.state.read(cx);
                                        (s.session_active, s.starting_session)
                                    };
                                    if starting {
                                        return;
                                    }
                                    if active {
                                        this.state.update(cx, |s, cx| {
                                            s.stop_session(cx);
                                            cx.notify();
                                        });
                                    } else {
                                        start_session(&this.state, cx);
                                    }
                                }),
                            )
                            .child(if starting_session {
                                "Starting…"
                            } else if session_active {
                                "Stop Session"
                            } else {
                                "Start Session"
                            }),

                        AppMode::Assessment => div()
                            .id("open-assessment-btn")
                            .px(px(15.0))
                            .py(px(9.0))
                            .rounded(px(10.0))
                            .bg(if assessment_busy { c.bg_pill } else { c.accent })
                            .hover(|st| {
                                if assessment_busy {
                                    st
                                } else {
                                    st.bg(c.accent_hover)
                                }
                            })
                            .cursor_pointer()
                            .text_size(px(12.5))
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(if assessment_busy {
                                c.text_muted
                            } else {
                                c.text_on_accent
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.state.update(cx, |s, cx| {
                                        s.open_assessment_overlay(cx);
                                        cx.notify();
                                    });
                                }),
                            )
                            .child("Open Overlay"),
                    }),
            )
    }
}
