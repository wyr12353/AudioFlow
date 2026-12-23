use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{AudioFlowApp, PopoverSlot};
use crate::i18n::t;
use crate::theme::{AppPalette, CONTROL_HEIGHT, FONT_MICRO, FONT_SUB, RADIUS_MINI};
use crate::views::widgets::{frosted_popover_box, lucide_icon};

pub fn render(
    app: &AudioFlowApp,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Option<AnyElement> {
    if app.rendered_popover != Some(PopoverSlot::DeviceContext) {
        return None;
    }
    let menu = app.rendered_device_context_menu.as_ref()?.clone();
    let device = app
        .devices
        .iter()
        .find(|device| device.endpoint_id == menu.endpoint_id)?
        .clone();
    let lang = app.lang();
    let display_name = app.device_display_name(&device);
    let animation = app.popover_progress.clamp(0.0, 1.0);
    let endpoint_select = device.endpoint_id.clone();
    let endpoint_default = device.endpoint_id.clone();
    let alias_key = device.device_key.clone();
    let alias_name = device.name.clone();
    let hide_key = device.device_key.clone();
    let is_default = device.is_default;

    let menu_item =
        |id: &'static str, label: String, selected: bool, danger: bool, pal: &AppPalette| {
            div()
                .id(id)
                .cursor_pointer()
                .h(px(CONTROL_HEIGHT))
                .px(px(10.0))
                .rounded(px(RADIUS_MINI))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .text_size(px(FONT_SUB))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if danger {
                    pal.danger
                } else if selected {
                    pal.accent
                } else {
                    pal.text_primary
                })
                .hover({
                    let hover = if danger {
                        pal.danger_soft
                    } else {
                        pal.bg_elevated
                    };
                    move |style| style.bg(hover)
                })
                .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
                .when(selected, |row| {
                    row.child(lucide_icon(IconName::Check, 14.0, pal.accent))
                })
        };

    let content = div()
        .p(px(6.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .px(px(10.0))
                .pt(px(6.0))
                .pb(px(8.0))
                .text_size(px(FONT_MICRO))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .truncate()
                .child(display_name),
        )
        .child(
            div()
                .h(px(1.0))
                .mx(px(6.0))
                .mb(px(4.0))
                .bg(pal.border_subtle),
        )
        .child(
            menu_item(
                "device-menu-select",
                t(lang, "deviceMenuSelect"),
                app.selected_endpoint_id.as_deref() == Some(device.endpoint_id.as_str()),
                false,
                pal,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_all_popovers(cx);
                this.select_device(endpoint_select.clone(), cx);
            })),
        )
        .child(
            menu_item(
                "device-menu-default",
                t(lang, "deviceMenuSetDefault"),
                is_default,
                false,
                pal,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.close_all_popovers(cx);
                if !is_default {
                    this.set_default_device(endpoint_default.clone(), cx);
                }
            })),
        )
        .child(
            menu_item(
                "device-menu-rename",
                t(lang, "deviceMenuRename"),
                false,
                false,
                pal,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_all_popovers(cx);
                this.open_device_alias_modal(alias_key.clone(), alias_name.clone(), window, cx);
            })),
        )
        .child(
            menu_item(
                "device-menu-hide",
                t(lang, "deviceMenuHide"),
                false,
                true,
                pal,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_all_popovers(cx);
                this.toggle_device_hidden(hide_key.clone(), window, cx);
            })),
        )
        .child(
            div()
                .h(px(1.0))
                .mx(px(6.0))
                .my(px(3.0))
                .bg(pal.border_subtle),
        )
        .child(
            menu_item(
                "device-menu-refresh",
                t(lang, "deviceMenuRefresh"),
                false,
                false,
                pal,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_all_popovers(cx);
                this.refresh_devices(cx);
            })),
        );

    Some(
        deferred(
            div()
                .id("device-context-menu-layer")
                .absolute()
                .left(px(menu.x))
                .top(px(menu.y + (1.0 - animation) * 4.0))
                .child(
                    frosted_popover_box(pal)
                        .w(px(224.0))
                        .occlude()
                        .opacity(animation)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(content),
                ),
        )
        .with_priority(2)
        .into_any_element(),
    )
}
