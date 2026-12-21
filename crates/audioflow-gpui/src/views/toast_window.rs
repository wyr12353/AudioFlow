use gpui_kit::*;

use crate::theme::{AppPalette, FONT_BODY, RADIUS_POPOVER};

pub fn window_size(text: &str) -> (f32, f32) {
    let units = text
        .chars()
        .map(|character| if character.is_ascii() { 0.56 } else { 1.0 })
        .sum::<f32>();
    let width = (units * 14.0 + 32.0).clamp(220.0, 440.0);
    let units_per_line = ((width - 32.0) / 14.0).max(1.0);
    let lines = (units / units_per_line).ceil().max(1.0) as usize;
    let height = (lines as f32 * 20.0 + 24.0).clamp(52.0, 108.0);
    (width, height)
}

pub struct ToastWindow {
    text: String,
    is_error: bool,
    pal: AppPalette,
}

impl ToastWindow {
    pub fn new(text: String, is_error: bool, pal: AppPalette) -> Self {
        Self {
            text,
            is_error,
            pal,
        }
    }
}

impl Render for ToastWindow {
    fn render(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (glaze, border, foreground) = if self.is_error {
            let glaze: Hsla = if self.pal.dark {
                rgba(0x2d1519c4).into()
            } else {
                rgba(0xfff1f2d6).into()
            };
            (glaze, self.pal.danger, self.pal.danger)
        } else {
            (
                self.pal.popover_bg,
                self.pal.border_strong,
                self.pal.text_primary,
            )
        };

        div()
            .size_full()
            .rounded(px(RADIUS_POPOVER))
            .overflow_hidden()
            .bg(glaze)
            .border_1()
            .border_color(border)
            .px(px(16.0))
            .py(px(12.0))
            .flex()
            .items_center()
            .text_color(foreground)
            .text_size(px(FONT_BODY))
            .font_weight(FontWeight::MEDIUM)
            .child(div().w_full().child(self.text.clone()))
    }
}
