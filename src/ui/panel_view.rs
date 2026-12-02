//! Frosted glass click-through floating overlay panel rendered with GPUI (unified Voice-Overlay style for both Interview & Assessment).

use crate::audio_loopback::AudioSource;
use crate::state::{AppMode, AppState};
use crate::theme::ThemeColors;
use crate::ui::keycap;
use gpui::{div, prelude::*, px, Context, Entity, Render, Window};

pub struct PanelView {
    state: Entity<AppState>,
}

impl PanelView {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

fn truncate_chars(text: &str, max: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = String::new();
    for (idx, ch) in normalized.chars().enumerate() {
        if idx >= max {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

impl Render for PanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.state.read(cx);
        let c = ThemeColors::for_mode_with_opacity(s.theme, s.opacity_pct);
        let mode = s.app_mode;
        let font_px = s.font_size as f32;
        let line_px = (font_px * 1.48).round();
        let scroll_handle = s.panel_scroll.clone();

        let bounds_size = window.bounds().size;
        let card_w = bounds_size.width.max(px(320.0));
        let card_h = bounds_size.height.max(px(200.0));
        let inner_w = (card_w - px(42.0)).max(px(200.0));
        let heard_text_w = (inner_w - px(26.0)).max(px(160.0));
        let reply_text_w = (inner_w - px(10.0)).max(px(180.0));
        let choice_text_w = (reply_text_w - px(82.0)).max(px(140.0));

        // Interview state snapshot
        let (heard, reply, turn_tag) = s.displayed_turn();
        let speech_active = s.speech_active;
        let busy_transcribing = s.busy_transcribing;
        let busy_replying = s.busy_replying;
        let paused = s.listening_paused;
        let audio_level = s.audio_level;
        let show_heard = s.show_heard;
        let audio_source = s.audio_source;

        // Assessment state snapshot
        let assessment_busy = s.assessment_busy;
        let watch_enabled = s.watch_enabled;
        let watch_info = s.watch_info.clone();
        let assessment_heading = s.assessment_heading.clone();
        let assessment_description = s.assessment_description.clone();
        let assessment_answer = s.assessment_answer.clone();

        let idle_label = match audio_source {
            AudioSource::DeviceOnly => "LISTENING · DEVICE AUDIO ONLY",
            AudioSource::DevicePlusMic => "LISTENING · DEVICE + MIC",
            AudioSource::MicOnly => "LISTENING · MIC ONLY",
        };

        let (dot_color, header_text): (gpui::Hsla, String) = match mode {
            AppMode::Interview => {
                if paused {
                    (c.status_warn, "PAUSED".to_string())
                } else if busy_replying {
                    (c.accent, "SAY THIS · STREAMING".to_string())
                } else if busy_transcribing {
                    (c.status_busy, "PARAKEET TRANSCRIBING…".to_string())
                } else if speech_active {
                    (c.status_busy, "HEARING AUDIO…".to_string())
                } else {
                    (c.status_ok, idle_label.to_string())
                }
            }
            AppMode::Assessment => {
                if assessment_busy {
                    (c.status_busy, format!("ASSESSMENT · {assessment_heading}"))
                } else if watch_enabled {
                    (c.status_ok, format!("ASSESSMENT · {assessment_heading}"))
                } else {
                    (c.accent, format!("ASSESSMENT · {assessment_heading}"))
                }
            }
        };

        div()
            .w(card_w)
            .h(card_h)
            .rounded(px(12.0))
            .overflow_hidden()
            .bg(c.bg_panel)
            .border_1()
            .border_color(c.border_strong)
            .px(px(20.0))
            .py(px(15.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            // Header bar (shared sleek Voice Overlay header)
            .child(
                div()
                    .w(inner_w)
                    .flex_none()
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
                            .items_center()
                            .gap(px(8.0))
                            .child(div().size(px(7.0)).rounded(px(3.5)).flex_none().bg(dot_color))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .font_weight(gpui::FontWeight::BOLD)
                                    .text_color(dot_color)
                                    .child(header_text),
                            ),
                    )
                    .child(match mode {
                        AppMode::Interview => div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .w(px(56.0))
                                    .h(px(4.0))
                                    .rounded(px(2.0))
                                    .bg(c.bg_inset)
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .h_full()
                                            .w(gpui::relative(audio_level.clamp(0.03, 1.0)))
                                            .bg(dot_color),
                                    ),
                            )
                            .when_some(turn_tag, |el, tag| {
                                el.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(6.0))
                                        .bg(c.bg_pill)
                                        .text_size(px(10.5))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(c.text_muted)
                                        .child(tag),
                                )
                            }),
                        AppMode::Assessment => div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .when(!watch_info.is_empty(), |el| {
                                el.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(2.0))
                                        .rounded(px(6.0))
                                        .bg(c.bg_pill)
                                        .text_size(px(10.0))
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(c.text_muted)
                                        .child(truncate_chars(&watch_info, 34)),
                                )
                            }),
                    }),
            )
            // Optional Heard transcript pill (Interview mode)
            .when(mode == AppMode::Interview && show_heard && !heard.is_empty(), |el| {
                el.child(
                    div()
                        .w(inner_w)
                        .flex_none()
                        .px(px(12.0))
                        .py(px(7.0))
                        .rounded(px(10.0))
                        .bg(c.bg_glass)
                        .border_1()
                        .border_color(c.border_glass)
                        .overflow_hidden()
                        .child(
                            div()
                                .w(heard_text_w)
                                .whitespace_normal()
                                .text_size(px(12.0))
                                .line_height(px(17.0))
                                .text_color(c.text_muted)
                                .child(format!("Heard: \"{heard}\"")),
                        ),
                )
            })
            // Scrollable main body (strictly constrained to inner_w)
            .child(
                div()
                    .id("panel-body-scroll")
                    .w(inner_w)
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&scroll_handle)
                    .pr(px(4.0))
                    .child(match mode {
                        AppMode::Interview => {
                            if reply.is_empty() {
                                div()
                                    .w(reply_text_w)
                                    .whitespace_normal()
                                    .text_size(px(14.0))
                                    .line_height(px(21.0))
                                    .text_color(c.text_muted)
                                    .child(if busy_replying {
                                        "Generating recite-ready response…"
                                    } else {
                                        "Waiting for speech… When the speaker pauses, your recite-ready reply will stream here."
                                    })
                            } else {
                                div()
                                    .w(reply_text_w)
                                    .whitespace_normal()
                                    .text_size(px(font_px))
                                    .line_height(px(line_px))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(c.text_primary)
                                    .child(reply)
                            }
                        }
                        AppMode::Assessment => {
                            let body = div().w(reply_text_w).flex().flex_col().gap(px(10.0));
                            if let Some(ans) = assessment_answer {
                                if !ans.choices.is_empty() {
                                    let exp = truncate_chars(&ans.explanation, 360);
                                    body.child(
                                        div().w(reply_text_w).flex().flex_col().gap(px(8.0)).children(
                                            ans.choices.into_iter().map(|choice| {
                                                div()
                                                    .w(reply_text_w)
                                                    .flex()
                                                    .items_baseline()
                                                    .gap(px(12.0))
                                                    .px(px(14.0))
                                                    .py(px(9.0))
                                                    .rounded(px(10.0))
                                                    .bg(c.bg_glass_active)
                                                    .border_1()
                                                    .border_color(c.border_accent)
                                                    .overflow_hidden()
                                                    .child(
                                                        div()
                                                            .flex_none()
                                                            .text_size(px((font_px + 10.0).min(34.0)))
                                                            .line_height(px((font_px + 14.0).min(38.0)))
                                                            .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                                            .text_color(c.accent)
                                                            .child(choice.label.to_uppercase()),
                                                    )
                                                    .child(
                                                        div()
                                                            .w(choice_text_w)
                                                            .whitespace_normal()
                                                            .text_size(px(font_px))
                                                            .line_height(px(line_px))
                                                            .font_weight(gpui::FontWeight::BOLD)
                                                            .text_color(c.text_primary)
                                                            .child(choice.text),
                                                    )
                                            }),
                                        ),
                                    )
                                    .when(!exp.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .w(reply_text_w)
                                                .whitespace_normal()
                                                .pt(px(2.0))
                                                .text_size(px((font_px - 3.5).max(12.5)))
                                                .line_height(px((font_px * 1.25).max(18.0)))
                                                .text_color(c.text_secondary)
                                                .child(exp),
                                        )
                                    })
                                } else {
                                    let text = if !assessment_description.is_empty() {
                                        assessment_description
                                    } else {
                                        ans.explanation
                                    };
                                    body.child(
                                        div()
                                            .w(reply_text_w)
                                            .whitespace_normal()
                                            .text_size(px(font_px))
                                            .line_height(px(line_px))
                                            .text_color(c.text_secondary)
                                            .child(text),
                                    )
                                }
                            } else {
                                let msg = if assessment_description.is_empty() {
                                    "Press Ctrl+Shift+F8 to capture and answer the selected screen area.".to_string()
                                } else {
                                    assessment_description
                                };
                                body.child(
                                    div()
                                        .w(reply_text_w)
                                        .whitespace_normal()
                                        .text_size(px(14.0))
                                        .line_height(px(21.0))
                                        .text_color(c.text_muted)
                                        .child(msg),
                                )
                            }
                        }
                    }),
            )
            // Compact single-row shortcut footer pinned inside card
            .child(
                div()
                    .w(inner_w)
                    .flex_none()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(c.border_glass)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(keycap("Space", c))
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(c.text_muted)
                                            .child("Hide"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(keycap("F8", c))
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(c.text_muted)
                                            .child(if mode == AppMode::Interview {
                                                "Now"
                                            } else {
                                                "Answer"
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(keycap("F9", c))
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(c.text_muted)
                                            .child("Setup"),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .child(keycap("F10", c))
                                    .child(
                                        div()
                                            .text_size(px(10.0))
                                            .text_color(c.text_muted)
                                            .child(if mode == AppMode::Interview {
                                                "Pause"
                                            } else {
                                                "Watch"
                                            }),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.0))
                            .child(keycap("Ctrl+Shift", c))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(c.text_subtle)
                                    .child("+ [ / ] · F2/F3"),
                            ),
                    ),
            )
    }
}
