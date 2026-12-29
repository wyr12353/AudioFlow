use super::*;
use crate::theme::{RADIUS_MINI};

#[allow(clippy::too_many_arguments)]
pub(super) fn settings_dropdown_opts<T: Into<SharedString>>(
    menu_id: &'static str,
    options: Vec<(T, SharedString)>,
    active_idx: Option<usize>,
    fallback_label: Option<SharedString>,
    width: f32,
    popover_width: f32,
    app: &AudioFlowApp,
    pal: &AppPalette,
    on_select: impl Fn(&mut AudioFlowApp, usize, &mut Window, &mut Context<AudioFlowApp>) + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    let is_open = app.settings_menu_open == Some(menu_id);
    let active_label = active_idx
        .and_then(|idx| options.get(idx).map(|(_, l)| l.clone()))
        .or(fallback_label)
        .unwrap_or_default();
    let on_select = std::rc::Rc::new(on_select);

    let popover = if app.rendered_popover == Some(PopoverSlot::Settings(menu_id)) {
        let p_anim = app.popover_progress.clamp(0.0, 1.0);
        let mut list = div()
            .max_h(px(268.0))
            .pr(px(8.0))
            .overflow_y_smooth_scrollbar()
            .id(SharedString::from(format!("{menu_id}-scroll")))
            .scrollbar_compact()
            .scrollbar_inset_y(px(3.0))
            .scrollbar_right(px(0.0))
            .flex()
            .flex_col()
            .gap(px(4.0));

        for (idx, (opt_id, label)) in options.into_iter().enumerate() {
            let opt_id = opt_id.into();
            let active = active_idx == Some(idx);
            let cb = std::rc::Rc::clone(&on_select);
            list = list.child(
                settings_popover_option(
                    SharedString::from(format!("{menu_id}-{idx}-{opt_id}")),
                    label,
                    active,
                    pal,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if !this.any_popover_open() {
                        return;
                    }
                    this.close_all_popovers(cx);
                    cb(this, idx, window, cx);
                })),
            );
        }

        Some(
            div()
                .absolute()
                .top(px(CONTROL_HEIGHT))
                .right_0()
                .w(px(0.0))
                .h(px(0.0))
                .child(anchored_popover_shell(
                    pal,
                    Anchor::TopRight,
                    0.0,
                    p_anim,
                    !is_open,
                    div()
                        .w(px(popover_width.max(200.0)))
                        .pl(px(6.0))
                        .py(px(6.0))
                        .pr(px(3.0))
                        .child(list),
                )),
        )
    } else {
        None
    };

    let trigger_w = width.max(168.0);

    div()
        .relative()
        .flex_shrink_0()
        .child(settings_select_trigger(
            menu_id,
            active_label,
            trigger_w,
            is_open,
            pal,
            cx,
        ))
        .when_some(popover, |el, p| el.child(p))
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn settings_dropdown<T: Into<SharedString>>(
    menu_id: &'static str,
    options: Vec<(T, SharedString)>,
    active_idx: usize,
    width: f32,
    app: &AudioFlowApp,
    pal: &AppPalette,
    on_select: impl Fn(&mut AudioFlowApp, usize, &mut Window, &mut Context<AudioFlowApp>) + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    settings_dropdown_opts(
        menu_id,
        options,
        Some(active_idx),
        None,
        width,
        width,
        app,
        pal,
        on_select,
        cx,
    )
}

pub(super) fn setting_group_box(
    title: impl Into<SharedString>,
    rows: Div,
    pal: &AppPalette,
) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(group_label(title, pal))
        .child(card_box_plain(pal).py(px(0.0)).px(px(SPACE_5)).child(rows))
}

#[allow(clippy::too_many_arguments)]
fn setting_row_inner(
    title: impl Into<SharedString>,
    desc: Option<SharedString>,
    control: AnyElement,
    first: bool,
    pal: &AppPalette,
    show_description: bool,
) -> Div {
    let mut row = div()
        .py(px(14.0))
        .when(!first, |el| el.border_t_1().border_color(pal.border_subtle))
        .min_h(px(40.0))
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap_x(px(SPACE_5))
        .gap_y(px(10.0));

    let mut text_col = div()
        .flex_1()
        .min_w(px(180.0))
        .overflow_hidden()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(FONT_BODY))
                .line_height(px(LINE_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .child(title.into()),
        );
    if show_description {
        if let Some(d) = desc {
            text_col = text_col.child(
                div()
                    .text_size(px(FONT_CAPTION))
                    .line_height(px(LINE_CAPTION))
                    .text_color(pal.text_secondary)
                    .child(d),
            );
        }
    }

    row = row
        .child(text_col)
        .child(div().max_w_full().flex_shrink_0().child(control));
    row
}

pub(super) fn setting_matches(
    query: &str,
    title: &str,
    desc: Option<&str>,
    keywords: &str,
) -> bool {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return true;
    }
    let hay = format!(
        "{} {} {}",
        title.to_lowercase(),
        desc.unwrap_or("").to_lowercase(),
        keywords.to_lowercase()
    );
    q.split_whitespace().all(|tok| hay.contains(tok))
}

pub(super) struct FilteredGroup {
    rows: Vec<AnyElement>,
}

impl FilteredGroup {
    pub(super) fn new() -> Self {
        Self { rows: Vec::new() }
    }

    pub(super) fn push_row(
        &mut self,
        query: &str,
        title: impl Into<SharedString>,
        desc: Option<SharedString>,
        keywords: &str,
        control: AnyElement,
        pal: &AppPalette,
    ) -> bool {
        self.push_row_inner(query, title.into(), desc, keywords, control, pal, true)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn push_hint(
        &mut self,
        query: &str,
        title: impl Into<SharedString>,
        desc: Option<SharedString>,
        keywords: &str,
        control: AnyElement,
        pal: &AppPalette,
    ) -> bool {
        self.push_row_inner(query, title.into(), desc, keywords, control, pal, true)
    }

    #[allow(clippy::too_many_arguments)]
    fn push_row_inner(
        &mut self,
        query: &str,
        title: SharedString,
        desc: Option<SharedString>,
        keywords: &str,
        control: AnyElement,
        pal: &AppPalette,
        show_description: bool,
    ) -> bool {
        if !setting_matches(query, title.as_ref(), desc.as_deref(), keywords) {
            return false;
        }
        let first = self.rows.is_empty();
        self.rows.push(
            setting_row_inner(title, desc, control, first, pal, show_description)
                .into_any_element(),
        );
        true
    }

    pub(super) fn push_custom(&mut self, element: AnyElement) {
        self.rows.push(element);
    }

    pub(super) fn finish(
        self,
        group_title: impl Into<SharedString>,
        pal: &AppPalette,
    ) -> Option<AnyElement> {
        if self.rows.is_empty() {
            return None;
        }
        let mut col = div().flex().flex_col();
        for r in self.rows {
            col = col.child(r);
        }
        Some(setting_group_box(group_title, col, pal).into_any_element())
    }
}

pub(super) fn switch_ctrl(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
    on_toggle: impl Fn(&mut AudioFlowApp, bool, &mut Window, &mut Context<AudioFlowApp>) + 'static,
    cx: &mut Context<AudioFlowApp>,
) -> AnyElement {
    animated_toggle_switch(
        id,
        checked,
        anim,
        pal,
        cx.listener(move |this, next, window, cx| {
            on_toggle(this, *next, window, cx);
        }),
    )
    .into_any_element()
}

pub(super) fn switch_ctrl_disabled(
    id: &'static str,
    checked: bool,
    anim: &AnimState,
    pal: &AppPalette,
) -> AnyElement {
    animated_toggle_switch_visual(id, checked, anim, pal)
        .opacity(0.42)
        .into_any_element()
}

pub(super) fn disabled_choice_display(
    label: impl Into<SharedString>,
    width: f32,
    pal: &AppPalette,
) -> AnyElement {
    let label = label.into();
    div()
        .cursor_default()
        .w(px(width.max(168.0)))
        .max_w_full()
        .h(px(CONTROL_HEIGHT))
        .px(px(SPACE_3))
        .rounded(px(RADIUS_CONTROL))
        .bg(pal.bg_elevated)
        .border_1()
        .border_color(pal.border_subtle)
        .opacity(0.45)
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .text_size(px(FONT_SUB))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_primary)
        .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
        .child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_secondary))
        .into_any_element()
}


/// Consistent dropdown trigger used by settings selects.
pub(super) fn settings_select_trigger(
    menu_id: &'static str,
    label: impl Into<SharedString>,
    width: f32,
    is_open: bool,
    pal: &AppPalette,
    cx: &mut Context<AudioFlowApp>,
) -> Stateful<Div> {
    let active_bg = pal.bg_surface_hover;
    div()
        .id(menu_id)
        .cursor_pointer()
        .w(px(width))
        .max_w_full()
        .h(px(CONTROL_HEIGHT))
        .px(px(SPACE_3))
        .rounded(px(RADIUS_CONTROL))
        .bg(pal.bg_elevated)
        .hover({
            let h = pal.bg_elevated_hover;
            let b = pal.border_strong;
            move |st| st.bg(h).border_color(b)
        })
        .active(move |st| st.bg(active_bg))
        .border_1()
        .border_color(if is_open {
            pal.accent
        } else {
            pal.border_subtle
        })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .text_size(px(FONT_SUB))
        .font_weight(FontWeight::MEDIUM)
        .text_color(pal.text_primary)
        .on_click(cx.listener(move |this, _, _, cx| {
            let opening = this.settings_menu_open != Some(menu_id);
            this.close_all_popovers(cx);
            if opening {
                this.settings_menu_open = Some(menu_id);
            }
            cx.notify();
        }))
        .child(div().flex_1().min_w(px(0.0)).truncate().child(label.into()))
        .child(lucide_icon(IconName::ChevronDown, 13.0, pal.text_secondary))
}

/// Shared row inside settings dropdown popovers.
pub(super) fn settings_popover_option(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    pal: &AppPalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .cursor_pointer()
        .flex_shrink_0()
        .h(px(CONTROL_HEIGHT))
        .min_h(px(CONTROL_HEIGHT))
        .px(px(11.0))
        .rounded(px(RADIUS_MINI))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.0))
        .bg(if active {
            pal.accent_soft
        } else {
            transparent_black()
        })
        .hover({
            let h = if active {
                pal.accent_soft
            } else {
                pal.subtle_hover_bg()
            };
            move |st| st.bg(h)
        })
        .active({
            let a = pal.subtle_active_bg();
            move |st| if active { st } else { st.bg(a) }
        })
        .text_size(px(FONT_BODY))
        .line_height(px(LINE_BODY))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        })
        .text_color(if active { pal.accent } else { pal.text_primary })
        .child(div().flex_1().min_w(px(0.0)).truncate().child(label.into()))
        .when(active, |el| {
            el.child(lucide_icon(IconName::Check, 13.5, pal.accent))
        })
}
