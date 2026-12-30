mod appearance;
mod audio;
mod backup;
mod diagnostics;
mod helpers;
mod tray;
mod updates;

use crate::smooth_scroll::SmoothScrollableElement;
use audioflow_core::updater;
use audioflow_core::{lock_unpoison, storage};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::anim::{AnimState, SpringPreset};
use crate::app::{
    ActiveModal, ActivePage, AudioFlowApp, PopoverSlot, SettingsSection, SettingsSubPage,
};
use crate::backdrop_blur;
use crate::i18n::{t, LANGUAGE_OPTIONS};
use crate::platform::file_dialog;
use crate::theme::{
    AppPalette, CONTROL_HEIGHT, FONT_BODY, FONT_CAPTION, FONT_MONO, FONT_PAGE, FONT_SUB, LINE_BODY,
    LINE_CAPTION, LINE_PAGE, RADIUS_CONTROL, RADIUS_PILL, SPACE_3, SPACE_4, SPACE_5, SPACE_6,
    SPACE_8,
};
use crate::views::widgets::{
    action_btn, action_btn_frame, action_btn_opts, anchored_popover_shell, animated_input,
    animated_toggle_switch,
    animated_toggle_switch_visual, card_box_plain, danger_btn, danger_btn_opts,
    format_audio_format, format_profile_summary, group_label, interactive_slider, lucide_icon,
    pill, refresh_icon_canvas,
};

fn settings_scroll_reset_token(
    is_searching: bool,
    search_generation: u64,
    active_subpage: Option<SettingsSubPage>,
    section: SettingsSection,
) -> u64 {
    if is_searching {
        1_000u64.wrapping_add(search_generation)
    } else if active_subpage == Some(SettingsSubPage::SupportedDrivers) {
        61
    } else {
        match section {
            SettingsSection::Appearance => 1,
            SettingsSection::General => 2,
            SettingsSection::Controls => 3,
            SettingsSection::Audio => 4,
            SettingsSection::Backup => 5,
            SettingsSection::Diagnostics => 6,
            SettingsSection::Updates => 7,
        }
    }
}

pub fn render_split(
    app: &AudioFlowApp,
    pal: &AppPalette,
    window: &mut Window,
    cx: &mut Context<AudioFlowApp>,
) -> (AnyElement, AnyElement) {
    let lang = app.lang();
    let viewport_w = f32::from(window.viewport_size().width);
    let compact = viewport_w < 1020.0;
    let sidebar_width = crate::views::sidebar::target_sidebar_width(false, viewport_w);
    let content_px = if compact { 18.0 } else { SPACE_6 };
    let s = &app.settings;
    let has_update = app.latest_update.as_ref().is_some_and(|u| u.has_update);

    let nav_items = [
        (
            SettingsSection::Appearance,
            IconName::Palette,
            t(lang, "secAppearance"),
        ),
        (
            SettingsSection::General,
            IconName::SlidersHorizontal,
            t(lang, "secGeneral"),
        ),
        (
            SettingsSection::Controls,
            IconName::Zap,
            t(lang, "secControls"),
        ),
        (
            SettingsSection::Audio,
            IconName::Headphones,
            t(lang, "secAudio"),
        ),
        (
            SettingsSection::Backup,
            IconName::Database,
            t(lang, "secData"),
        ),
        (
            SettingsSection::Diagnostics,
            IconName::Activity,
            t(lang, "secDiagnostics"),
        ),
        (
            SettingsSection::Updates,
            IconName::Info,
            t(lang, "secAbout"),
        ),
    ];

    let query = app.settings_query.trim().to_lowercase();
    let is_searching = !query.is_empty();
    let mut search_results = Vec::new();
    let mut sections_with_results = Vec::new();
    if is_searching {
        let groups = appearance::collect_appearance_groups(app, s, lang, &query, pal, cx);
        if !groups.is_empty() {
            sections_with_results.push(SettingsSection::Appearance);
            search_results.extend(groups);
        }
        let groups =
            tray::collect_tray_groups(app, s, lang, &query, pal, SettingsSection::General, cx);
        if !groups.is_empty() {
            sections_with_results.push(SettingsSection::General);
            search_results.extend(groups);
        }
        let groups =
            tray::collect_tray_groups(app, s, lang, &query, pal, SettingsSection::Controls, cx);
        if !groups.is_empty() {
            sections_with_results.push(SettingsSection::Controls);
            search_results.extend(groups);
        }
        let groups = audio::collect_audio_groups(app, s, lang, &query, pal, cx);
        if !groups.is_empty() {
            sections_with_results.push(SettingsSection::Audio);
            search_results.extend(groups);
        }
        let groups = backup::collect_backup_groups(app, lang, &query, pal, cx);
        if !groups.is_empty() {
            sections_with_results.push(SettingsSection::Backup);
            search_results.extend(groups);
        }
        let groups =
            diagnostics::collect_diagnostics_groups(app, s, compact, lang, &query, pal, cx);
        if !groups.is_empty() {
            sections_with_results.push(SettingsSection::Diagnostics);
            search_results.extend(groups);
        }
        let groups = updates::collect_update_groups(app, s, lang, &query, pal, cx);
        if !groups.is_empty() {
            sections_with_results.push(SettingsSection::Updates);
            search_results.extend(groups);
        }
    }
    let visible_nav: Vec<_> = nav_items
        .iter()
        .filter(|(section, _, _)| !is_searching || sections_with_results.contains(section))
        .cloned()
        .collect();

    let active_title = nav_items
        .iter()
        .find(|(sec, _, _)| *sec == app.settings_section)
        .map(|(_, _, lbl)| lbl.clone())
        .unwrap_or_else(|| t(lang, "settings"));

    // Left 264px `.settings-sidebar` matching original SettingsPage.tsx
    let active_nav_idx = visible_nav
        .iter()
        .position(|(sec, _, _)| *sec == app.settings_section);
    let mut nav_col = div().flex().flex_col().gap(px(3.0));
    for (sec, icon, label) in visible_nav {
        let is_cur = app.settings_section == sec;
        let show_dot = sec == SettingsSection::Updates && has_update;
        let hover_bg = if is_cur {
            transparent_black()
        } else if pal.translucent {
            pal.bg_active_rail
        } else {
            pal.bg_elevated
        };
        nav_col = nav_col.child(
            div()
                .id(SharedString::from(format!("set-nav-{sec:?}")))
                .cursor_pointer()
                .h(px(42.0))
                .px(px(13.0))
                .rounded(px(RADIUS_CONTROL))
                .hover(move |st| st.bg(hover_bg))
                .flex()
                .items_center()
                .gap(px(10.0))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let prev_sec = this.settings_section;
                    let clearing_search = !this.settings_query.is_empty();
                    let leaving_subpage = this.settings_subpage.is_some();
                    if prev_sec != sec || clearing_search || leaving_subpage {
                        this.close_all_popovers(cx);
                        if clearing_search {
                            this.settings_query.clear();
                            this.settings_search_input
                                .update(cx, |state, cx| state.set_value("", window, cx));
                        }
                        this.settings_subpage = None;
                        this.settings_section = sec;
                        let offset_y = if clearing_search || (leaving_subpage && prev_sec == sec) {
                            -12.0
                        } else if sec.nav_index() < prev_sec.nav_index() {
                            -14.0
                        } else {
                            14.0
                        };
                        this.anim
                            .trigger_content_slide("settings-section", offset_y, 180);
                        if sec == SettingsSection::Diagnostics {
                            this.refresh_diagnostics(cx);
                        }
                        cx.notify();
                    }
                }))
                .child(lucide_icon(
                    icon,
                    16.0,
                    if is_cur {
                        pal.accent
                    } else {
                        pal.text_secondary
                    },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(FONT_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .text_color(if is_cur {
                            pal.accent
                        } else {
                            pal.text_secondary
                        })
                        .child(label),
                )
                .when(show_dot, |el| {
                    el.child(
                        div()
                            .ml_auto()
                            .flex_shrink_0()
                            .w(px(7.0))
                            .h(px(7.0))
                            .rounded(px(RADIUS_PILL))
                            .bg(pal.accent),
                    )
                }),
        );
    }

    let settings_sidebar = div()
        .w(px(sidebar_width))
        .h_full()
        .flex_shrink_0()
        .bg(pal.bg_chrome)
        .pt(px(12.0))
        .pb(px(16.0))
        .px(px(12.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .id("set-back")
                .cursor_pointer()
                .flex_shrink_0()
                .h(px(42.0))
                .px(px(13.0))
                .rounded(px(RADIUS_CONTROL))
                .bg(pal.bg_elevated)
                .hover({
                    let h = pal.bg_elevated_hover;
                    let b = pal.border_strong;
                    move |st| st.bg(h).border_color(b)
                })
                .active({
                    let a = pal.bg_surface_hover;
                    move |st| st.bg(a)
                })
                .border_1()
                .border_color(pal.border_subtle)
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(FONT_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.navigate_to(ActivePage::Device, cx);
                }))
                .child(lucide_icon(IconName::ArrowLeft, 16.0, pal.text_secondary))
                .child(t(lang, "settingsBack")),
        )
        .child(
            div().w_full().flex_shrink_0().child(
                animated_input(&app.settings_search_input, pal)
                    .prefix(lucide_icon(IconName::Search, 14.0, pal.text_muted))
                    .cleanable(true)
                    .bg(if pal.dark {
                        pal.bg_canvas
                    } else {
                        pal.bg_surface
                    })
                    .rounded(px(crate::theme::RADIUS_CONTROL)),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .mt(px(2.0))
                .child(
                    div()
                        .relative()
                        .w_full()
                        .when_some(active_nav_idx, |el, idx| {
                            let pill_y = app.anim.sample_spring_px(
                                "settings-nav-active-y",
                                idx as f32 * 45.0,
                                SpringPreset::Snappy,
                            );
                            el.child(
                                div()
                                    .absolute()
                                    .left(px(0.0))
                                    .right(px(0.0))
                                    .top(px(pill_y))
                                    .h(px(42.0))
                                    .rounded(px(RADIUS_CONTROL))
                                    .bg(pal.accent_soft),
                            )
                        })
                        .child(nav_col),
                )
                .overflow_y_smooth_scrollbar()
                .id("settings-nav-scroll")
                .scrollbar_compact()
                .scrollbar_inset_y(px(4.0))
                .scrollbar_right(px(0.0)),
        );

    let active_subpage = if is_searching {
        None
    } else {
        app.settings_subpage
    };

    // Right section content cards — unified per-item search results when query is non-empty
    let section_body: AnyElement = if is_searching {
        if search_results.is_empty() {
            card_box_plain(pal)
                .text_size(px(FONT_SUB))
                .text_color(pal.text_muted)
                .child(t(lang, "settingsSearchEmpty"))
                .into_any_element()
        } else {
            let mut col = div().flex().flex_col().gap(px(18.0));
            for g in search_results {
                col = col.child(g);
            }
            col.into_any_element()
        }
    } else if let Some(SettingsSubPage::SupportedDrivers) = active_subpage {
        diagnostics::render_supported_drivers_subpage(app, compact, lang, pal)
    } else {
        match app.settings_section {
            SettingsSection::Appearance => appearance::render_appearance(app, s, lang, pal, cx),
            SettingsSection::General => tray::render_general(app, s, lang, pal, cx),
            SettingsSection::Controls => tray::render_controls(app, s, lang, pal, cx),
            SettingsSection::Audio => audio::render_audio(app, s, lang, pal, cx),
            SettingsSection::Backup => backup::render_backup(app, s, lang, pal, cx),
            SettingsSection::Updates => updates::render_updates(app, s, lang, pal, cx),
            SettingsSection::Diagnostics => {
                diagnostics::render_diagnostics(app, s, compact, lang, pal, cx)
            }
        }
    };

    let page_header: AnyElement = if is_searching {
        div()
            .min_w(px(0.0))
            .text_size(px(FONT_PAGE))
            .line_height(px(LINE_PAGE))
            .font_weight(FontWeight::BOLD)
            .text_color(pal.text_primary)
            .truncate()
            .child(t(lang, "settingsSearchResults"))
            .into_any_element()
    } else if let Some(SettingsSubPage::SupportedDrivers) = active_subpage {
        let driver_count = app
            .diagnostics_cache
            .as_ref()
            .map(|d| d.supported_drivers.len());
        let hover_fg = pal.text_primary;
        let hover_bg = pal.bg_elevated;
        let active_bg = pal.bg_elevated_hover;
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .id("set-subpage-back")
                    .cursor_pointer()
                    .self_start()
                    .ml(px(-8.0))
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(RADIUS_CONTROL))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(FONT_SUB))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .hover(move |st| st.bg(hover_bg).text_color(hover_fg))
                    .active(move |st| st.bg(active_bg))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_settings_subpage(cx);
                    }))
                    .child(lucide_icon(IconName::ArrowLeft, 14.0, pal.text_secondary))
                    .child(t(lang, "secDiagnostics")),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .min_w(px(0.0))
                            .text_size(px(FONT_PAGE))
                            .line_height(px(LINE_PAGE))
                            .font_weight(FontWeight::BOLD)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(t(lang, "groupSupportedBrands")),
                    )
                    .when_some(driver_count, |el, count| {
                        el.child(
                            pill(format!("{count}"), pal.bg_elevated, pal.text_secondary)
                                .flex_shrink_0()
                                .font_family(FONT_MONO),
                        )
                    }),
            )
            .into_any_element()
    } else {
        div()
            .min_w(px(0.0))
            .text_size(px(FONT_PAGE))
            .line_height(px(LINE_PAGE))
            .font_weight(FontWeight::BOLD)
            .text_color(pal.text_primary)
            .truncate()
            .child(active_title)
            .into_any_element()
    };

    let (sec_offset_y, sec_opacity) = app.anim.sample_content_slide("settings-section");
    let settings_content = div()
        .relative()
        .w_full()
        .when(sec_offset_y.abs() > 0.05, |el| el.top(px(sec_offset_y)))
        .when(sec_opacity < 0.999, |el| el.opacity(sec_opacity))
        .flex()
        .flex_col()
        .items_center()
        .child(
        div()
            .w_full()
            .max_w(px(820.0))
            .min_w(px(0.0))
            .px(px(content_px))
            .pt(px(if compact { SPACE_5 } else { SPACE_6 }))
            .pb(px(SPACE_8))
            .flex()
            .flex_col()
            .gap(px(SPACE_4))
            .child(page_header)
            .child(section_body),
    );

    let scroll_reset_token = settings_scroll_reset_token(
        is_searching,
        app.settings_search_gen,
        active_subpage,
        app.settings_section,
    );

    let settings_main = div()
        .size_full()
        .bg(pal.workspace_bg)
        .overflow_hidden()
        .child(
            settings_content
                .h_full()
                .overflow_y_smooth_scrollbar()
                .id("settings-scroll")
                .reset_on_change(scroll_reset_token)
                .scrollbar_inset_y(px(8.0))
                .scrollbar_right(px(2.0)),
        );

    (
        settings_sidebar.into_any_element(),
        settings_main.into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::settings_scroll_reset_token;
    use crate::app::{SettingsSection, SettingsSubPage};

    #[test]
    fn settings_search_scroll_token_tracks_query_generation() {
        let first = settings_scroll_reset_token(true, 1, None, SettingsSection::Audio);
        let second = settings_scroll_reset_token(true, 2, None, SettingsSection::Audio);
        assert_ne!(first, second);
        assert_ne!(first, 100);
        assert_ne!(second, 100);
        assert_eq!(
            settings_scroll_reset_token(false, 2, None, SettingsSection::Audio),
            4
        );
        assert_eq!(
            settings_scroll_reset_token(
                false,
                2,
                Some(SettingsSubPage::SupportedDrivers),
                SettingsSection::Diagnostics,
            ),
            61
        );
    }
}
