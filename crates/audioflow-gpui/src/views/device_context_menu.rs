use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{AudioFlowApp, PopoverSlot};
use crate::i18n::{t, t_fmt};
use crate::theme::{
    AppPalette, CONTROL_HEIGHT, FONT_BODY, FONT_MICRO, FONT_MONO, FONT_SUB, LINE_BODY,
    LINE_CAPTION, RADIUS_MINI,
};
use crate::views::dashboard_immersive::device_meta_line;
use crate::views::widgets::{frosted_popover_box, lucide_icon, text_tooltip};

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
    let meta = device_meta_line(app, &device, " · ", "FW v");
    let animation = app.popover_progress.clamp(0.0, 1.0);
    let endpoint_select = device.endpoint_id.clone();
    let endpoint_default = device.endpoint_id.clone();
    let alias_key = device.device_key.clone();
    let alias_name = device.name.clone();
    let hide_key = device.device_key.clone();
    let support_link = audioflow_core::device_db::official_support_link_for_device(
        device.vid.or_else(|| device.usb_pnp.as_ref().map(|p| p.vid)),
        device.pid.or_else(|| device.usb_pnp.as_ref().map(|p| p.pid)),
        &device.name,
        None,
        device
            .usb_pnp
            .as_ref()
            .and_then(|p| p.product.as_deref()),
        device
            .capabilities
            .as_ref()
            .filter(|c| !c.is_software_eq)
            .map(|c| c.driver_id.as_str()),
    );
    let is_selected = app.selected_endpoint_id.as_deref() == Some(device.endpoint_id.as_str());
    let is_default = device.is_default;
    let hover_bg = pal.subtle_hover_bg();
    let active_bg = pal.subtle_active_bg();

    let menu_item = |id: &'static str,
                     label: SharedString,
                     selected: bool,
                     disabled: bool,
                     danger: bool,
                     pal: &AppPalette| {
        let hover = if danger { pal.danger_soft } else { hover_bg };
        let press = if danger {
            pal.danger.opacity(0.22)
        } else {
            active_bg
        };
        div()
            .id(id)
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .active(move |style| style.bg(press))
            })
            .when(disabled, |el| el.cursor_default().opacity(0.65))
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
                .pb(px(7.0))
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(
                    div()
                        .min_w(px(0.0))
                        .text_size(px(FONT_BODY))
                        .line_height(px(LINE_BODY))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .truncate()
                        .child(display_name),
                )
                .when(!meta.is_empty(), |el| {
                    el.child(
                        div()
                            .font_family(FONT_MONO)
                            .text_size(px(FONT_MICRO))
                            .line_height(px(LINE_CAPTION))
                            .text_color(pal.text_muted)
                            .child(meta),
                    )
                }),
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
                is_selected,
                is_selected,
                false,
                pal,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.any_popover_open() || is_selected {
                    return;
                }
                this.close_all_popovers(cx);
                this.select_device(endpoint_select.clone(), cx);
            })),
        )
        .child(
            menu_item(
                "device-menu-default",
                t(lang, "deviceMenuSetDefault"),
                is_default,
                is_default,
                false,
                pal,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.any_popover_open() || is_default {
                    return;
                }
                this.close_all_popovers(cx);
                this.set_default_device(endpoint_default.clone(), cx);
            })),
        )
        .child(
            menu_item(
                "device-menu-rename",
                t(lang, "deviceMenuRename"),
                false,
                false,
                false,
                pal,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.any_popover_open() {
                    return;
                }
                this.close_all_popovers(cx);
                this.open_device_alias_modal(alias_key.clone(), alias_name.clone(), window, cx);
            })),
        )
        .when_some(support_link, |el, link| {
            let tip = t_fmt(lang, "officialSupportTooltip", &[("{brand}", link.brand)]);
            el.child(
                menu_item(
                    "device-menu-support",
                    t(lang, "deviceMenuOfficialSupport"),
                    false,
                    false,
                    false,
                    pal,
                )
                .child(lucide_icon(IconName::ExternalLink, 13.0, pal.text_muted))
                .tooltip(text_tooltip(tip))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.any_popover_open() {
                        return;
                    }
                    this.close_all_popovers(cx);
                    if let Err(e) = audioflow_core::updater::open_allowed_url(link.url) {
                        this.notify(e, true, cx);
                    }
                })),
            )
        })
        .child(
            menu_item(
                "device-menu-hide",
                t(lang, "deviceMenuHide"),
                false,
                false,
                true,
                pal,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if !this.any_popover_open() {
                    return;
                }
                this.close_all_popovers(cx);
                this.toggle_device_hidden(hide_key.clone(), window, cx);
            })),
        );

    let slide_y = (1.0 - animation) * -6.0;
    Some(
        deferred(
            anchored()
                .position(point(px(menu.x), px(menu.y + slide_y)))
                .anchor(Anchor::TopLeft)
                .snap_to_window_with_margin(Edges::all(px(12.0)))
                .child(
                    frosted_popover_box(pal)
                        .id("device-context-menu-layer")
                        .w(px(200.0))
                        .occlude()
                        .when(animation < 0.999, |el| el.opacity(animation))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_mouse_down(MouseButton::Right, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_scroll(|_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(content),
                ),
        )
        .with_priority(2)
        .into_any_element(),
    )
}
