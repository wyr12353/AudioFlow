//! Isolated 30 FPS child views for the PEQ Studio peak meter and RTA spectrum overlay.
//!
//! By hosting high-frequency audio meter updates in dedicated GPUI leaf entities,
//! music playback repaints ONLY the two peak bars and 64 translucent RTA quads at
//! 30 FPS — completely avoiding full-window re-renders of the title bar, sidebar,
//! PEQ curve biquad math, and 1–32 row band table on every 33 ms tick.

use audioflow_core::audio_meter::{MeterSnapshot, RTA_BINS};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::app::{ActivePage, AudioFlowApp, PeqViewMode};
use crate::theme::{FONT_MONO, FONT_NANO, RADIUS_PILL};
use crate::views::peq_editor::graph::{GRAPH_PAD_B, GRAPH_PAD_L, GRAPH_PAD_R, GRAPH_PAD_T};
use crate::views::widgets::{pill, text_tooltip};

pub struct PeqMeterBarView {
    parent: WeakEntity<AudioFlowApp>,
    pub snapshot: MeterSnapshot,
    pub limiter_gr_mdb: u32,
}

impl PeqMeterBarView {
    pub fn new(parent: WeakEntity<AudioFlowApp>) -> Self {
        Self {
            parent,
            snapshot: MeterSnapshot::default(),
            limiter_gr_mdb: 0,
        }
    }

    pub fn update_snapshot(&mut self, next: &MeterSnapshot, cx: &mut Context<Self>) {
        if self.snapshot.peak_l_db != next.peak_l_db
            || self.snapshot.peak_r_db != next.peak_r_db
            || self.snapshot.clipped_l != next.clipped_l
            || self.snapshot.clipped_r != next.clipped_r
        {
            self.snapshot.active = next.active;
            self.snapshot.peak_l_db = next.peak_l_db;
            self.snapshot.peak_r_db = next.peak_r_db;
            self.snapshot.clipped_l = next.clipped_l;
            self.snapshot.clipped_r = next.clipped_r;
            cx.notify();
        }
    }

    pub fn update_limiter_gr_mdb(&mut self, gr_mdb: u32, cx: &mut Context<Self>) {
        if self.limiter_gr_mdb != gr_mdb {
            self.limiter_gr_mdb = gr_mdb;
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        let empty = MeterSnapshot::default();
        self.update_snapshot(&empty, cx);
        self.update_limiter_gr_mdb(0, cx);
    }
}

impl Render for PeqMeterBarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(parent) = self.parent.upgrade() else {
            return div().into_any_element();
        };
        let (pal, active_page, show_limiter_gr) = {
            let app = parent.read(cx);
            let show = app.active_device().is_some_and(|d| d.uses_soft_eq_peq())
                && app
                    .draft_hw
                    .as_ref()
                    .is_some_and(|h| h.soft_dsp_extras.limiter_enabled);
            (app.palette(), app.active_page, show)
        };
        let limiter_gr_mdb = if show_limiter_gr {
            self.limiter_gr_mdb
        } else {
            0
        };
        if active_page != ActivePage::Peq {
            return div().into_any_element();
        }

        let snap = &self.snapshot;
        let norm_db = |db: f32| ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let fill_l = norm_db(snap.peak_l_db);
        let fill_r = norm_db(snap.peak_r_db);
        let clipped = snap.clipped_l || snap.clipped_r;
        let bar_row = |ch: &'static str, pct: f32, ch_clip: bool| {
            let col = if ch_clip {
                pal.danger
            } else if pct > 0.85 {
                pal.warn
            } else {
                pal.ok
            };
            div()
                .flex()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .w(px(10.0))
                        .text_size(px(FONT_NANO))
                        .font_family(FONT_MONO)
                        .text_color(pal.text_muted)
                        .child(ch),
                )
                .child(
                    div()
                        .w(px(74.0))
                        .h(px(5.0))
                        .rounded(px(RADIUS_PILL))
                        .bg(pal.bg_elevated)
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(px((pct * 74.0).round()))
                                .rounded(px(RADIUS_PILL))
                                .bg(col),
                        ),
                )
        };

        let parent_weak = self.parent.clone();
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(3.0))
                    .child(bar_row("L", fill_l, snap.clipped_l))
                    .child(bar_row("R", fill_r, snap.clipped_r)),
            )
            .when(limiter_gr_mdb >= 100, |el| {
                let db = limiter_gr_mdb as f32 / 1000.0;
                el.child(
                    pill(format!("GR -{db:.1} dB"), pal.warn_soft, pal.warn).font_family(FONT_MONO),
                )
            })
            .when(clipped, |el| {
                let hover_bg = pal.danger.opacity(0.28);
                let active_bg = pal.danger.opacity(0.38);
                el.child(
                    div()
                        .id("peq-clip-reset")
                        .cursor_pointer()
                        .rounded(px(crate::theme::RADIUS_PILL))
                        .hover(move |s| s.bg(hover_bg))
                        .active(move |s| s.bg(active_bg))
                        .tooltip(text_tooltip("CLIP"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(app) = parent_weak.upgrade() {
                                app.update(cx, |app, _| {
                                    app.audio_meter.reset_clip_latch();
                                });
                            }
                            this.snapshot.clipped_l = false;
                            this.snapshot.clipped_r = false;
                            cx.notify();
                        }))
                        .child(pill("CLIP", pal.danger_soft, pal.danger)),
                )
            })
            .into_any_element()
    }
}

pub struct PeqRtaOverlayView {
    parent: WeakEntity<AudioFlowApp>,
    pub spectrum: [f32; RTA_BINS],
}

impl PeqRtaOverlayView {
    pub fn new(parent: WeakEntity<AudioFlowApp>) -> Self {
        Self {
            parent,
            spectrum: [0.0; RTA_BINS],
        }
    }

    pub fn update_spectrum(&mut self, next: [f32; RTA_BINS], cx: &mut Context<Self>) {
        if self.spectrum != next {
            self.spectrum = next;
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.update_spectrum([0.0; RTA_BINS], cx);
    }
}

impl Render for PeqRtaOverlayView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(parent) = self.parent.upgrade() else {
            return div().into_any_element();
        };
        let (rta_enabled, active_page, view_mode, accent) = {
            let app = parent.read(cx);
            (
                app.rta_enabled,
                app.active_page,
                app.peq_view_mode,
                app.palette().accent,
            )
        };
        if active_page != ActivePage::Peq || !rta_enabled || view_mode == PeqViewMode::Deviation {
            return div().into_any_element();
        }

        let spec = self.spectrum;
        let bar_color = accent.opacity(0.18);
        let pad_l = GRAPH_PAD_L;
        let pad_r = GRAPH_PAD_R;
        let pad_t = GRAPH_PAD_T;
        let pad_b = GRAPH_PAD_B;

        div()
            .absolute()
            .inset_0()
            .child(
                canvas(
                    |bounds, _, _| bounds,
                    move |bounds, _, window, _| {
                        let x0 = f32::from(bounds.origin.x) + pad_l;
                        let y0 = f32::from(bounds.origin.y) + pad_t;
                        let w = (f32::from(bounds.size.width) - pad_l - pad_r).max(20.0);
                        let h = (f32::from(bounds.size.height) - pad_t - pad_b).max(20.0);
                        let n = spec.len();
                        let bar_w = (w / (n as f32)).max(1.5);
                        for (i, &lvl) in spec.iter().enumerate() {
                            if lvl <= 0.008 {
                                continue;
                            }
                            let bh = (lvl * h * 0.92).max(1.5);
                            let bx = x0 + (i as f32) * (w / (n as f32));
                            let by = y0 + h - bh;
                            let rect = Bounds::new(
                                point(px(bx), px(by)),
                                size(px((bar_w - 1.2).max(1.0)), px(bh)),
                            );
                            window.paint_quad(fill(rect, bar_color));
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
