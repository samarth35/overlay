//! Full-monitor drag-to-select screen area picker in GPUI.

use crate::screen_ocr::CaptureRegion;
use crate::state::AppState;
use crate::theme::ThemeColors;
use crate::win32_overlay::{get_cursor_pos, MonitorRect};
use gpui::{
    div, prelude::*, px, App, Context, CursorStyle, Entity, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Render, Window,
};

pub struct RegionPickerView {
    state: Entity<AppState>,
    bounds: MonitorRect,
    focus_handle: FocusHandle,
    logical_origin: Option<Point<Pixels>>,
    logical_current: Option<Point<Pixels>>,
    physical_origin: Option<(i32, i32)>,
    physical_current: Option<(i32, i32)>,
    finished: bool,
}

impl RegionPickerView {
    pub fn new(
        state: Entity<AppState>,
        bounds: MonitorRect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle);
        Self {
            state,
            bounds,
            focus_handle,
            logical_origin: None,
            logical_current: None,
            physical_origin: None,
            physical_current: None,
            finished: false,
        }
    }

    fn clamped_cursor(&self) -> (i32, i32) {
        let (x, y) = get_cursor_pos();
        (
            x.clamp(self.bounds.left, self.bounds.right),
            y.clamp(self.bounds.top, self.bounds.bottom),
        )
    }

    fn complete(
        &mut self,
        region: Option<CaptureRegion>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.finished {
            return;
        }
        self.finished = true;
        window.remove_window();
        self.state.update(cx, |s, cx| {
            s.finish_region(region, cx);
            cx.notify();
        });
    }

    fn on_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.button == MouseButton::Right {
            self.complete(None, window, cx);
            return;
        }
        if ev.button == MouseButton::Left {
            let phys = self.clamped_cursor();
            self.physical_origin = Some(phys);
            self.physical_current = Some(phys);
            self.logical_origin = Some(ev.position);
            self.logical_current = Some(ev.position);
            cx.notify();
        }
    }

    fn on_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.physical_origin.is_some() {
            self.physical_current = Some(self.clamped_cursor());
            self.logical_current = Some(ev.position);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, ev: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.button != MouseButton::Left {
            return;
        }
        let Some(origin) = self.physical_origin else {
            return;
        };
        let end = self.clamped_cursor();
        let left = origin.0.min(end.0);
        let right = origin.0.max(end.0);
        let top = origin.1.min(end.1);
        let bottom = origin.1.max(end.1);

        let region = if right - left >= 40 && bottom - top >= 40 {
            Some(CaptureRegion {
                left,
                top,
                right,
                bottom,
            })
        } else {
            None
        };
        self.complete(region, window, cx);
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key.as_str() == "escape" {
            self.complete(None, window, cx);
        }
    }
}

impl Focusable for RegionPickerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for RegionPickerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ThemeColors::for_mode(self.state.read(cx).theme);
        let selection = match (
            self.logical_origin,
            self.logical_current,
            self.physical_origin,
            self.physical_current,
        ) {
            (Some(lo), Some(lc), Some(po), Some(pc)) => {
                let x = lo.x.min(lc.x);
                let y = lo.y.min(lc.y);
                let w = (lo.x - lc.x).abs();
                let h = (lo.y - lc.y).abs();
                let pw = (po.0 - pc.0).abs();
                let ph = (po.1 - pc.1).abs();
                Some((x, y, w, h, pw, ph))
            }
            _ => None,
        };

        div()
            .id("region-picker-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .relative()
            .bg(c.picker_scrim)
            .cursor(CursorStyle::Crosshair)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .w_full()
                    .pt(px(24.0))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(18.0))
                            .py(px(10.0))
                            .rounded(px(999.0))
                            .bg(c.bg_panel)
                            .border_1()
                            .border_color(c.border_accent)
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(div().size(px(8.0)).rounded(px(4.0)).bg(c.accent))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                    .text_color(c.text_primary)
                                    .child("Drag around one question and all its choices"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(c.text_muted)
                                    .child("·  Esc or Right-click to cancel"),
                            ),
                    ),
            )
            .when_some(selection, |el, (x, y, w, h, pw, ph)| {
                let valid = pw >= 40 && ph >= 40;
                let border_col = if valid { c.accent } else { c.status_warn };
                el.child(
                    div()
                        .absolute()
                        .left(x)
                        .top(y)
                        .w(w)
                        .h(h)
                        .bg(c.picker_fill)
                        .border_2()
                        .border_color(border_col)
                        .child(
                            div()
                                .absolute()
                                .right(px(0.0))
                                .bottom(px(-26.0))
                                .px(px(8.0))
                                .py(px(2.0))
                                .rounded(px(6.0))
                                .bg(c.bg_panel)
                                .border_1()
                                .border_color(border_col)
                                .text_size(px(11.0))
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .text_color(border_col)
                                .child(format!("{pw} × {ph} px")),
                        ),
                )
            })
    }
}
