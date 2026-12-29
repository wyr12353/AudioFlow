use super::*;

impl AudioFlowApp {
    #[allow(clippy::too_many_arguments)]
    fn render_page_layer(
        &self,
        page: ActivePage,
        pal: &AppPalette,
        splash_corner_record: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
        allow_corner_fillet: bool,
        is_outgoing: bool,
        allow_device_slide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (sidebar_el, body) = match page {
            ActivePage::Settings => {
                let (sb, main) = settings_page::render_split(self, pal, window, cx);
                (Some(sb), main)
            }
            ActivePage::Peq => (None, peq_editor::render(self, pal, window, cx)),
            ActivePage::Device => {
                let main = if self.settings.dashboard_layout == "bento" {
                    dashboard_bento::render(self, pal, window, cx)
                } else {
                    dashboard_immersive::render(self, pal, window, cx)
                };
                (Some(sidebar::render(self, pal, is_outgoing, window, cx)), main)
            }
        };

        let show_sidebar = sidebar_el.is_some();
        let corner_r = crate::theme::RADIUS_WORKSPACE_CORNER;
        let chrome_bg = pal.bg_chrome;
        let workspace_corner_fillet = (show_sidebar
            && (allow_corner_fillet || splash_corner_record.is_some()))
        .then(|| {
            let corner_record = splash_corner_record.clone();
            div()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .w(px(corner_r))
                .h(px(corner_r))
                .child(
                    canvas(
                        move |bounds, _, _| {
                            if let Some(slot) = corner_record.as_ref() {
                                slot.set(Some(bounds));
                            }
                            bounds
                        },
                        move |bounds, _, window, _| {
                            // During splash fade-in or semi-transparent page cross-transitions,
                            // skip direct framebuffer corner replacement to avoid punching a
                            // transparent wedge through the underlying layer.
                            if allow_corner_fillet {
                                window.paint_concave_corner_fillet(bounds, px(corner_r), chrome_bg);
                            }
                        },
                    )
                    .size_full(),
                )
        });

        let workspace_inner_border = div()
            .absolute()
            .inset_0()
            .border_t_1()
            .border_color(pal.border_subtle)
            .when(show_sidebar, |el| {
                el.border_l_1().rounded_tl(px(corner_r))
            });

        let (dev_offset_y, dev_opacity) = if page == ActivePage::Device && allow_device_slide {
            self.anim.sample_content_slide("device-switch")
        } else {
            (0.0, 1.0)
        };
        let body_slot = div()
            .relative()
            .size_full()
            .when(dev_offset_y.abs() > 0.05, |el| el.top(px(dev_offset_y)))
            .when(dev_opacity < 0.999, |el| el.opacity(dev_opacity))
            .child(body);

        let workspace_shell = div()
            .relative()
            .size_full()
            .when(show_sidebar, |el| {
                el.bg(pal.workspace_bg).rounded_tl(px(corner_r))
            })
            .overflow_hidden()
            .child(body_slot)
            .when_some(workspace_corner_fillet, |el, fillet| el.child(fillet))
            .child(workspace_inner_border);

        div()
            .flex()
            .size_full()
            .overflow_hidden()
            .when_some(sidebar_el, |el, sb| el.child(sb))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .when(show_sidebar, |el| el.bg(pal.bg_chrome))
                    .overflow_hidden()
                    .child(workspace_shell),
            )
            .into_any_element()
    }
}

impl Render for AudioFlowApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.anim.begin_frame();
        crate::views::widgets::clear_stale_switch_drag(cx);
        let reduce_motion = cx.reduce_motion();
        self.anim.set_reduce_motion(reduce_motion);

        // Poll active theme ripple BEFORE resolving `self.palette()` so that when a
        // retracting circle finishes closing back to radius 0, the pending theme commits
        // in the exact same frame with zero 1-frame flash.
        let mut active_theme_ripple = self.anim.active_theme_ripple();
        if let Some((ref ripple, _)) = active_theme_ripple {
            let vp = window.viewport_size();
            let vp_w = f32::from(vp.width).max(1.0);
            let vp_h = f32::from(vp.height).max(1.0);
            if (vp_w - ripple.captured_viewport.0).abs() > 2.0
                || (vp_h - ripple.captured_viewport.1).abs() > 2.0
            {
                self.anim.cancel_theme_ripple();
                active_theme_ripple = None;
            }
        }
        for retired_img in self.anim.take_retired_theme_images() {
            let _ = window.drop_image(retired_img);
        }
        for retired_img in backdrop_blur::take_retired_images() {
            let _ = window.drop_image(retired_img);
        }
        if active_theme_ripple.is_none() {
            if let Some(pending) = self.pending_theme_after_ripple.take() {
                self.update_settings_with(|s| s.theme = pending, window, cx);
            }
        }

        if self.reveal_window_pending {
            self.reveal_window_pending = false;
            if let Some(img_path) = self.active_device_image_path() {
                backdrop_blur::ensure_photo_loaded_sync(&img_path);
            }
            if let Some(hwnd) = dwm::window_hwnd_raw(window) {
                dwm::show_and_focus_window(hwnd);
            }
            cx.activate(true);
            window.activate_window();
        }

        let modal_open = !matches!(self.active_modal, ActiveModal::None) && !self.modal_closing;
        let modal_presence = Presence::new(
            ElementId::from(("modal-presence", self.modal_gen as usize)),
            modal_open,
        )
        .transition(Transition::new(Duration::from_millis(if reduce_motion {
            0
        } else if modal_open {
            200
        } else {
            180
        })))
        .sample(window, cx);
        self.modal_progress = modal_presence.progress;
        if !modal_presence.should_render() && self.modal_closing {
            self.active_modal = ActiveModal::None;
            self.modal_closing = false;
        }
        // Release GPU textures and cached AutoEQ index whenever those modals are no
        // longer active — including when another modal preempts them via `open_modal`.
        if !matches!(self.active_modal, ActiveModal::ShareCard) {
            if let Some(img) = self.share_preview_img.take() {
                let _ = window.drop_image(img);
            }
            if let Some(img) = self.share_prev_preview_img.take() {
                let _ = window.drop_image(img);
            }
        } else if self.share_prev_preview_img.is_some()
            && self.anim.enter_progress("share-card-fade") >= 0.999
        {
            if let Some(img) = self.share_prev_preview_img.take() {
                let _ = window.drop_image(img);
            }
        }
        if !matches!(self.active_modal, ActiveModal::AutoEq(_)) && !self.autoeq_syncing {
            if !self.autoeq_results.is_empty() {
                self.autoeq_results.clear();
                self.autoeq_results.shrink_to_fit();
            }
            let mut idx = lock_unpoison(&self.state.autoeq_index);
            if !idx.is_empty() {
                idx.clear();
                idx.shrink_to_fit();
            }
        }
        // Modal focus scope: auto-focus the primary text input when present,
        // otherwise focus the dialog frame, and restore window focus after close.
        if modal_open && self.modal_focus_pending {
            self.modal_focus_pending = false;
            match &self.active_modal {
                ActiveModal::Profile { .. } => {
                    self.profile_name_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                ActiveModal::EditDeviceAlias { .. } => {
                    self.device_alias_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                ActiveModal::HeadphonePreset { .. } => {
                    self.hp_name_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                ActiveModal::AutoEq(AutoEqModalMode::Import)
                    if self.autoeq_tab == AutoEqImportTab::Online =>
                {
                    self.autoeq_search_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                ActiveModal::ShareCard => {
                    self.share_subtitle_input
                        .update(cx, |input, cx| input.focus(window, cx));
                }
                _ => {
                    self.modal_focus.focus(window, cx);
                }
            }
        }
        if matches!(self.active_modal, ActiveModal::None) && self.modal_restore_focus_pending {
            self.modal_restore_focus_pending = false;
            self.root_focus.focus(window, cx);
        }
        if self.root_focus_pending {
            self.root_focus_pending = false;
            if matches!(self.active_modal, ActiveModal::None) && self.editing_band_cell.is_none() {
                self.root_focus.focus(window, cx);
            }
        }

        let current_popover = self.open_popover_slot();
        if let Some(slot) = current_popover {
            if self.rendered_popover != Some(slot) {
                self.rendered_popover = Some(slot);
                self.popover_gen = self.popover_gen.wrapping_add(1);
            }
            if slot == PopoverSlot::DeviceContext {
                self.rendered_device_context_menu = self.device_context_menu.clone();
            }
            if matches!(slot, PopoverSlot::BandNodeContext(_)) {
                self.rendered_band_node_context_menu = self.band_node_context_menu;
            }
        }
        let popover_presence = Presence::new(
            ElementId::from(("popover-presence", self.popover_gen as usize)),
            current_popover.is_some(),
        )
        .transition(Transition::new(Duration::from_millis(if reduce_motion {
            0
        } else if current_popover.is_some() {
            180
        } else {
            150
        })))
        .sample(window, cx);
        self.popover_progress = popover_presence.progress;
        if !popover_presence.should_render() && current_popover.is_none() {
            self.rendered_popover = None;
            self.rendered_device_context_menu = None;
            self.rendered_band_node_context_menu = None;
        }

        let toast_visible = self.toast.as_ref().is_some_and(|t| !t.dismissing);
        let toast_key = self.toast.as_ref().map(|t| t.seq).unwrap_or(0) as usize;
        let toast_presence = Presence::new(
            ElementId::from(("toast-presence", toast_key)),
            toast_visible,
        )
        .transition(Transition::new(Duration::from_millis(if reduce_motion {
            0
        } else if toast_visible {
            220
        } else {
            180
        })))
        .sample(window, cx);
        if !toast_presence.should_render() && !toast_visible {
            self.toast = None;
        }

        let pal = self.palette();
        let (backdrop_opacity, content_opacity, logo_opacity) = if self.splash_done {
            (0.0, 1.0, 0.0)
        } else {
            self.splash_transition_layers(reduce_motion)
        };
        let show_sidebar = matches!(self.active_page, ActivePage::Device | ActivePage::Settings);
        let corner_r = crate::theme::RADIUS_WORKSPACE_CORNER;
        let splash_corner_bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));

        let active_page_transition = self.anim.active_page_transition().filter(|(tr, _)| {
            if tr.to == self.active_page && tr.from != self.active_page {
                true
            } else {
                self.anim.cancel_page_transition();
                false
            }
        });

        let page_stage = if let Some((tr, sample)) = active_page_transition {
            let outgoing = (sample.out_opacity > 0.005).then(|| {
                let layer =
                    self.render_page_layer(tr.from, &pal, None, true, true, false, window, cx);
                div()
                    .id("page-transition-outgoing")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(sample.out_offset_x))
                    .w_full()
                    .overflow_hidden()
                    .opacity(sample.out_opacity)
                    .child(layer)
                    .child(div().absolute().inset_0().occlude())
            });
            let incoming = (sample.in_opacity > 0.005).then(|| {
                let layer = self.render_page_layer(
                    tr.to,
                    &pal,
                    None,
                    true,
                    false,
                    false,
                    window,
                    cx,
                );
                div()
                    .id("page-transition-incoming")
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .left(px(sample.in_offset_x))
                    .w_full()
                    .overflow_hidden()
                    .when(sample.in_opacity < 0.999, |el| el.opacity(sample.in_opacity))
                    .child(layer)
            });
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_hidden()
                .when_some(outgoing, |el, layer| el.child(layer))
                .when_some(incoming, |el, layer| el.child(layer))
        } else {
            let active_layer = self.render_page_layer(
                self.active_page,
                &pal,
                Some(Rc::clone(&splash_corner_bounds)),
                self.splash_done,
                false,
                true,
                window,
                cx,
            );
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .overflow_hidden()
                .child(active_layer)
        };

        let mut root = div()
            .relative()
            .track_focus(&self.root_focus)
            .flex()
            .flex_col()
            .size_full()
            .bg(if pal.translucent {
                transparent_black()
            } else {
                pal.bg_chrome
            })
            .text_color(pal.text_primary)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key_down(ev, window, cx);
            }))
            .child(title_bar::render(self, &pal, window, cx))
            .child(page_stage);

        if self.any_popover_open() {
            root = root.child(
                deferred(
                    div()
                        .id("popover-dismiss-backdrop")
                        .absolute()
                        .inset_0()
                        .block_mouse_except_scroll()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.close_all_popovers(cx);
                            }),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(|this, _, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.close_all_popovers(cx);
                            }),
                        )
                        .on_mouse_up(MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        })
                        .on_scroll(cx.listener(|this, _, _, cx| {
                            this.close_all_popovers(cx);
                        })),
                )
                .with_priority(1),
            );
        }

        if let Some(menu) = crate::views::device_context_menu::render(self, &pal, cx) {
            root = root.child(menu);
        }

        if let Some(menu) = peq_editor::render_band_node_context_menu(self, &pal, cx) {
            root = root.child(menu);
        }

        if let Some(modal_el) = modals::render_active_modal(self, &pal, window, cx) {
            root = root.child(modal_el);
        }

        if let Some(toast) = &self.toast {
            let tp = toast_presence.progress.clamp(0.0, 1.0);
            if toast_presence.should_render() && tp > 0.005 {
                let offset_y = (1.0 - tp) * 14.0;
                let (glaze, border, fg, icon) = if toast.is_error {
                    let glaze: Hsla = if pal.dark {
                        rgba(0x2d1519d6).into()
                    } else {
                        rgba(0xfff1f2e6).into()
                    };
                    (
                        glaze,
                        pal.danger,
                        pal.danger,
                        gpui_kit::assets::IconName::CircleAlert,
                    )
                } else {
                    (
                        pal.popover_bg,
                        pal.border_strong,
                        pal.text_primary,
                        gpui_kit::assets::IconName::CircleCheck,
                    )
                };
                let icon_color = if toast.is_error { pal.danger } else { pal.ok };
                let toast_box = crate::views::widgets::frosted_surface_box(
                    &pal,
                    crate::theme::RADIUS_POPOVER,
                    glaze,
                    border,
                )
                .id("app-toast-banner")
                .cursor_pointer()
                .occlude()
                .absolute()
                .right(px(22.0))
                .bottom(px(18.0 - offset_y))
                .max_w(px(420.0))
                .when(tp < 0.999, |el| el.opacity(tp))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(cx.listener(|this, _, _, cx| {
                    this.dismiss_toast(cx);
                }))
                .child(
                    div()
                        .relative()
                        .px(px(14.0))
                        .py(px(10.0))
                        .flex()
                        .items_center()
                        .gap(px(10.0))
                        .child(crate::views::widgets::lucide_icon(icon, 16.0, icon_color))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_color(fg)
                                .text_size(px(crate::theme::FONT_SUB))
                                .line_height(px(crate::theme::LINE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .child(toast.text.clone()),
                        )
                        .child(crate::views::widgets::lucide_icon(
                            gpui_kit::assets::IconName::X,
                            13.0,
                            pal.text_muted,
                        )),
                );
                root = root.child(deferred(toast_box).with_priority(20));
            }
        }

        if let Some((ripple, p)) = active_theme_ripple {
            let has_snapshot = ripple.old_frame.is_some();
            let top_inset = if has_snapshot || !pal.translucent {
                0.0
            } else {
                crate::theme::CONTROL_HEIGHT
            };
            let ripple_overlay = canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let w = f32::from(bounds.size.width).max(1.0);
                    let h = f32::from(bounds.size.height).max(1.0);
                    let ox = ripple.origin_x - f32::from(bounds.origin.x);
                    let oy = ripple.origin_y - f32::from(bounds.origin.y);
                    let max_r = ox.max(w - ox).hypot(oy.max(h - oy)) + 16.0;
                    let r = (p * max_r).max(0.0);
                    let center = point(
                        px(f32::from(bounds.origin.x) + ox),
                        px(f32::from(bounds.origin.y) + oy),
                    );

                    if let Some(old_frame) = ripple.old_frame.as_ref() {
                        if r <= 0.25 {
                            // At radius ~0 (launch or final retract frame), paint the full
                            // captured frame with no cutout so no center pinhole ever leaks.
                            let _ = window.paint_image(
                                bounds,
                                bounds,
                                Corners::default(),
                                old_frame.clone(),
                                0,
                                false,
                            );
                        } else {
                            // True view-transition circular reveal: renders the captured previous
                            // frame outside radius `r` and discards pixels inside `r` on the GPU
                            // with a smooth anti-aliased edge, unveiling the live new theme.
                            let softness = (r * 0.5).clamp(0.5, 2.0);
                            let _ = window.paint_image_with_circle_hole(
                                bounds,
                                center,
                                px(r),
                                px(softness),
                                old_frame.clone(),
                                0,
                            );
                        }
                    } else {
                        // Graceful fallback if window capture is unavailable: soft translucent
                        // veil that never blanks out the UI.
                        let fade = (1.0 - p).clamp(0.0, 1.0);
                        let bw = max_r;
                        let outer_r = r + bw;
                        let mask_bounds = Bounds::new(
                            point(center.x - px(outer_r), center.y - px(outer_r)),
                            size(px(outer_r * 2.0), px(outer_r * 2.0)),
                        );
                        window.paint_quad(quad(
                            mask_bounds,
                            px(outer_r),
                            transparent_black(),
                            px(bw),
                            ripple.old_bg.opacity(fade * 0.45),
                            BorderStyle::Solid,
                        ));
                    }

                    // Subtle luminous frontier ring riding the expanding/retracting boundary.
                    let ring_in = (p / 0.06).clamp(0.0, 1.0);
                    let ring_out = (1.0 - p).clamp(0.0, 1.0).powf(1.35);
                    let ring_alpha = ring_in * ring_out * 0.28;
                    if r > 1.0 && ring_alpha > 0.005 {
                        let edge_bounds = Bounds::new(
                            point(center.x - px(r), center.y - px(r)),
                            size(px(r * 2.0), px(r * 2.0)),
                        );
                        window.paint_quad(quad(
                            edge_bounds,
                            px(r),
                            transparent_black(),
                            px(1.5),
                            ripple.accent.opacity(ring_alpha),
                            BorderStyle::Solid,
                        ));
                    }
                },
            )
            .size_full();
            root = root.child(
                deferred(
                    div()
                        .absolute()
                        .top(px(top_inset))
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .overflow_hidden()
                        .child(ripple_overlay),
                )
                .with_priority(30),
            );
        }

        let mut frame = div().relative().size_full();
        if !self.splash_done && backdrop_opacity > 0.001 {
            frame = frame.child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(pal.bg_canvas)
                    .opacity(backdrop_opacity),
            );
        }
        frame = frame.child(root.opacity(content_opacity));
        if !self.splash_done && show_sidebar && content_opacity > 0.001 {
            // Paint the concave corner wedge at full opacity matching the exact
            // splash-stage chrome surface so the top-left corner stays seamlessly
            // rounded throughout the entire content fade-in.
            let overlay_a = pal.bg_chrome.a * content_opacity;
            let splash_fillet_bg: Hsla = if overlay_a > 0.001 {
                let dst = pal.bg_canvas.to_rgb();
                let src = pal.bg_chrome.to_rgb();
                Rgba {
                    r: dst.r + (src.r - dst.r) * overlay_a,
                    g: dst.g + (src.g - dst.g) * overlay_a,
                    b: dst.b + (src.b - dst.b) * overlay_a,
                    a: 1.0,
                }
                .into()
            } else {
                pal.bg_canvas
            };
            frame = frame.child(
                div().absolute().inset_0().child(
                    canvas(
                        |_, _, _| {},
                        move |_, _, window, _| {
                            let Some(bounds) = splash_corner_bounds.get() else {
                                return;
                            };
                            let x0 = f32::from(bounds.origin.x);
                            let y0 = f32::from(bounds.origin.y);
                            let r = corner_r;
                            let k = 0.552_284_8_f32;
                            let mut pb = PathBuilder::fill();
                            pb.move_to(point(px(x0), px(y0)));
                            pb.line_to(point(px(x0 + r), px(y0)));
                            pb.cubic_bezier_to(
                                point(px(x0), px(y0 + r)),
                                point(px(x0 + r * (1.0 - k)), px(y0)),
                                point(px(x0), px(y0 + r * (1.0 - k))),
                            );
                            pb.close();
                            if let Ok(path) = pb.build() {
                                window.paint_path(path, splash_fillet_bg);
                            }
                        },
                    )
                    .size_full(),
                ),
            );
        }

        if !self.splash_done {
            let (icon_opacity, icon_scale) = self.splash_logo_state(reduce_motion);
            let icon_size = 108.0 * icon_scale;
            let icon_radius = 26.0 * icon_scale;
            let icon_shadows = splash_logo_shadows(pal.dark, icon_scale);
            let icon = backdrop_blur::app_icon_image(cx).map(|icon_img| {
                div()
                    .w(px(icon_size))
                    .h(px(icon_size))
                    .rounded(px(icon_radius))
                    .shadow(icon_shadows)
                    .child(
                        canvas(
                            |bounds, _, _| bounds,
                            move |bounds, _, window, _| {
                                let _ = window.paint_image(
                                    bounds,
                                    bounds,
                                    Corners::all(px(icon_radius)),
                                    icon_img.clone(),
                                    0,
                                    false,
                                );
                            },
                        )
                        .size_full(),
                    )
                    .opacity(icon_opacity)
            });
            let splash = div()
                .id("startup-splash")
                .absolute()
                .inset_0()
                .occlude()
                .flex()
                .items_center()
                .justify_center()
                .when(logo_opacity < 0.999, |el| el.opacity(logo_opacity))
                .when_some(icon, |el, icon| el.child(icon));
            frame = frame.child(deferred(splash).with_priority(100));
        }

        let update_shimmer_active = !reduce_motion
            && self.active_page == ActivePage::Settings
            && self.settings_section == SettingsSection::Updates
            && self
                .update_progress
                .as_ref()
                .is_some_and(|p| p.stage != "error");
        if self.anim.has_active() || update_shimmer_active {
            window.request_animation_frame_clean();
        }

        frame
    }
}

pub(super) const SPLASH_LOGO_ANIMATION_MS: u64 = 720;

fn splash_logo_shadows(dark: bool, scale: f32) -> Vec<gpui_kit::BoxShadow> {
    if dark {
        vec![
            gpui_kit::BoxShadow::new(px(0.0), px(18.0 * scale), rgba(0x000000b3).into())
                .blur_radius(px(44.0 * scale))
                .spread_radius(px(-4.0 * scale)),
            gpui_kit::BoxShadow::new(px(0.0), px(8.0 * scale), rgba(0x00000080).into())
                .blur_radius(px(18.0 * scale))
                .spread_radius(px(-2.0 * scale)),
            gpui_kit::BoxShadow::new(px(0.0), px(2.0 * scale), rgba(0x00000066).into())
                .blur_radius(px(6.0 * scale)),
        ]
    } else {
        vec![
            gpui_kit::BoxShadow::new(px(0.0), px(18.0 * scale), rgba(0x0f172a47).into())
                .blur_radius(px(42.0 * scale))
                .spread_radius(px(-6.0 * scale)),
            gpui_kit::BoxShadow::new(px(0.0), px(8.0 * scale), rgba(0x0f172a33).into())
                .blur_radius(px(18.0 * scale))
                .spread_radius(px(-3.0 * scale)),
            gpui_kit::BoxShadow::new(px(0.0), px(2.0 * scale), rgba(0x0f172a21).into())
                .blur_radius(px(6.0 * scale)),
        ]
    }
}
pub(super) const SPLASH_MAX_WAIT_MS: u64 = 4_000;
pub(super) const SPLASH_LOGO_FADE_MS: u64 = 140;
pub(super) const SPLASH_BACKDROP_FADE_MS: u64 = 220;
pub(super) const SPLASH_CONTENT_FADE_MS: u64 = 220;
pub(super) const SPLASH_TRANSITION_MS: u64 = SPLASH_BACKDROP_FADE_MS + SPLASH_CONTENT_FADE_MS;

pub(super) fn splash_transition_layers_at(elapsed: Duration) -> (f32, f32, f32) {
    let backdrop_progress =
        (elapsed.as_secs_f32() / (SPLASH_BACKDROP_FADE_MS as f32 / 1000.0)).clamp(0.0, 1.0);
    let content_elapsed = elapsed.saturating_sub(Duration::from_millis(SPLASH_BACKDROP_FADE_MS));
    let content_progress =
        (content_elapsed.as_secs_f32() / (SPLASH_CONTENT_FADE_MS as f32 / 1000.0)).clamp(0.0, 1.0);
    let content_opacity = css_ease(content_progress);
    let logo_progress =
        (elapsed.as_secs_f32() / (SPLASH_LOGO_FADE_MS as f32 / 1000.0)).clamp(0.0, 1.0);
    (
        css_ease(backdrop_progress),
        content_opacity,
        1.0 - css_ease(logo_progress),
    )
}

pub(super) fn splash_logo_animation(elapsed: Duration, reduce_motion: bool) -> (f32, f32) {
    if reduce_motion {
        return (1.0, 1.0);
    }

    const KEYFRAMES: [(f32, f32, f32); 4] = [
        (0.0, 0.0, 0.90),
        (0.50, 1.0, 1.012),
        (0.76, 1.0, 0.997),
        (1.0, 1.0, 1.0),
    ];

    let progress =
        (elapsed.as_secs_f32() / (SPLASH_LOGO_ANIMATION_MS as f32 / 1000.0)).clamp(0.0, 1.0);
    for frames in KEYFRAMES.windows(2) {
        let (from, to) = (frames[0], frames[1]);
        if progress <= to.0 {
            let local = ((progress - from.0) / (to.0 - from.0)).clamp(0.0, 1.0);
            let eased = ease_out(local);
            return (
                from.1 + (to.1 - from.1) * eased,
                from.2 + (to.2 - from.2) * eased,
            );
        }
    }
    (1.0, 1.0)
}

