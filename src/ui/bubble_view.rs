//! Minimalist crisp status dot indicator rendered with GPUI when the overlay is collapsed.

use crate::state::{AppMode, AppState};
use crate::theme::hexa;
use gpui::{div, prelude::*, px, BoxShadow, Context, Entity, Render, Window};

pub struct BubbleView {
    state: Entity<AppState>,
}

impl BubbleView {
    pub fn new(state: Entity<AppState>, cx: &mut Context<Self>) -> Self {
        cx.observe(&state, |_, _, cx| cx.notify()).detach();
        Self { state }
    }
}

impl Render for BubbleView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (busy, active_signal, warn_state) = {
            let s = self.state.read(cx);
            match s.app_mode {
                AppMode::Interview => (
                    s.busy_transcribing || s.busy_replying,
                    s.speech_active,
                    s.listening_paused,
                ),
                AppMode::Assessment => (
                    s.assessment_busy || s.capturing_pending,
                    s.watch_pending,
                    false,
                ),
            }
        };

        let halo = if warn_state {
            hexa(0xf59e0b44)
        } else if busy || active_signal {
            hexa(0xfbbf2455)
        } else {
            hexa(0xa8e6c044)
        };

        let core = if warn_state {
            hexa(0xf59e0bff)
        } else if busy || active_signal {
            hexa(0xfde68aff)
        } else {
            hexa(0xa8e6c0ff)
        };

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .size(px(16.0))
                    .rounded(px(8.0))
                    .bg(halo)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .size(px(10.0))
                            .rounded(px(5.0))
                            .bg(core)
                            .shadow(vec![BoxShadow {
                                color: hexa(0x00000090),
                                offset: gpui::point(px(0.0), px(1.0)),
                                blur_radius: px(4.0),
                                spread_radius: px(0.0),
                            }]),
                    ),
            )
    }
}
