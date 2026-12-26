use super::*;

/// Silky-smooth GPU-sampled Immersive Hero atmosphere (zero concentric banding)
/// that also publishes its painted screen-space bounds so frosted glass cards
/// clip and sample their exact Gaussian-blurred slice in real time while scrolling.
pub fn immersive_backdrop_canvas(
    pal: &AppPalette,
    sharp_img: Option<Arc<RenderImage>>,
    record_bounds: Option<Rc<Cell<Bounds<Pixels>>>>,
) -> AnyElement {
    let fallback_bg = pal.bg_canvas;
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            if let Some(ref slot) = record_bounds {
                slot.set(bounds);
            }
            if let Some(ref img) = sharp_img {
                let img_bounds = backdrop_blur::padded_image_bounds(bounds, img);
                let _ = window.paint_image(
                    bounds,
                    img_bounds,
                    Corners::default(),
                    img.clone(),
                    0,
                    false,
                );
            } else {
                window.paint_quad(fill(bounds, fallback_bg));
            }
        },
    )
    .size_full()
    .into_any_element()
}

/// Bento hero media spotlight backdrop (silky GPU-sampled smooth radial glow).
/// Adapts corner radii between side-by-side (`left` rounded) and stacked (`top` rounded) layouts.
pub fn bento_media_backdrop_canvas(pal: &AppPalette, stacked: bool, cx: &App) -> AnyElement {
    let spotlight = backdrop_blur::bento_spotlight_texture(pal.dark, cx);
    let fallback = pal.bg_recessed;
    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let r = px(RADIUS_CARD - 1.0);
            let radii = if stacked {
                Corners {
                    top_left: r,
                    top_right: r,
                    bottom_right: px(0.0),
                    bottom_left: px(0.0),
                }
            } else {
                Corners {
                    top_left: r,
                    top_right: px(0.0),
                    bottom_right: px(0.0),
                    bottom_left: r,
                }
            };
            if let Some(ref img) = spotlight {
                let img_bounds = backdrop_blur::padded_image_bounds(bounds, img);
                let _ = window.paint_image(bounds, img_bounds, radii, img.clone(), 0, false);
            } else {
                window.paint_quad(fill(bounds, fallback).corner_radii(radii));
            }
        },
    )
    .size_full()
    .into_any_element()
}

thread_local! {
    /// Cached stroked vector paths for the device illustrations, keyed by
    /// `(kind, path slot)` and holding the most recent canvas scale. Bounded to
    /// one entry per slot so resizing the window never grows the cache forever.
    static DEVICE_ARTWORK_PATHS: RefCell<HashMap<(DeviceArtworkKind, u8), (u32, Path)>> =
        RefCell::new(HashMap::new());
}

fn cached_device_path(
    kind: DeviceArtworkKind,
    scale: f32,
    slot: u8,
    build: impl FnOnce() -> Option<Path>,
) -> Option<Path> {
    let key = (kind, slot);
    let scale_bits = scale.to_bits();
    DEVICE_ARTWORK_PATHS.with(|cache| {
        if let Some((cached_scale, path)) = cache.borrow().get(&key) {
            if *cached_scale == scale_bits {
                return Some(path.clone());
            }
        }
        let path = build()?;
        cache.borrow_mut().insert(key, (scale_bits, path.clone()));
        Some(path)
    })
}

/// Exact port of all 7 vector illustrations in `src/components/DeviceArtwork.tsx`
/// using the original `360 x 180` viewBox coordinates and dual-theme industrial hardware palette.
pub fn device_vector_artwork_canvas(
    kind: DeviceArtworkKind,
    pal: &AppPalette,
    width_px: f32,
    height_px: f32,
) -> AnyElement {
    let dark = pal.dark;
    let accent = pal.accent;

    canvas(
        |bounds, _, _| bounds,
        move |bounds, _, window, _| {
            let bw = f32::from(bounds.size.width).max(1.0);
            let bh = f32::from(bounds.size.height).max(1.0);
            let scale = (bw / 360.0).min(bh / 180.0);
            let ox = f32::from(bounds.origin.x) + (bw - 360.0 * scale) * 0.5;
            let oy = f32::from(bounds.origin.y) + (bh - 180.0 * scale) * 0.5;

            let sx = |x: f32| ox + x * scale;
            let sy = |y: f32| oy + y * scale;
            let ss = |v: f32| v * scale;
            let lx = |x: f32| x * scale;
            let ly = |y: f32| y * scale;
            let path_offset = point(px(ox), px(oy));

            // Exact CSS variables from `.device-artwork` (app.css lines 3598-3608)
            let art_body: Hsla = if dark {
                rgba(0xf2f4f824).into()
            } else {
                rgba(0xf4f8fff0).into()
            };
            let art_stroke: Hsla = if dark {
                rgba(0xf2f4f852).into()
            } else {
                rgba(0x1e293b3d).into()
            };
            let art_window: Hsla = if dark {
                rgba(0x1214178f).into()
            } else {
                rgba(0xeef4ffeb).into()
            };
            let art_window_stroke: Hsla = if dark {
                rgba(0xf2f4f829).into()
            } else {
                accent.opacity(0.24)
            };
            let art_detail: Hsla = if dark {
                rgba(0xf2f4f857).into()
            } else {
                rgba(0x3341555c).into()
            };
            let art_detail_soft: Hsla = if dark {
                rgba(0xf2f4f83d).into()
            } else {
                rgba(0x4755693d).into()
            };
            let art_accent_fill: Hsla = if dark {
                accent.opacity(0.22)
            } else {
                accent.opacity(0.16)
            };

            let paint_rect = |window: &mut Window,
                              x: f32,
                              y: f32,
                              w: f32,
                              h: f32,
                              rx: f32,
                              bg: Hsla,
                              stroke_w: f32,
                              stroke_c: Hsla| {
                let b = Bounds::new(point(px(sx(x)), px(sy(y))), size(px(ss(w)), px(ss(h))));
                if stroke_w > 0.0 {
                    window.paint_quad(quad(
                        b,
                        px(ss(rx)),
                        bg,
                        px((ss(stroke_w)).max(1.0)),
                        stroke_c,
                        BorderStyle::Solid,
                    ));
                } else {
                    window.paint_quad(fill(b, bg).corner_radii(px(ss(rx))));
                }
            };

            let paint_circle = |window: &mut Window,
                                cx: f32,
                                cy: f32,
                                r: f32,
                                bg: Hsla,
                                stroke_w: f32,
                                stroke_c: Hsla| {
                paint_rect(
                    window,
                    cx - r,
                    cy - r,
                    r * 2.0,
                    r * 2.0,
                    r,
                    bg,
                    stroke_w,
                    stroke_c,
                );
            };

            match kind {
                DeviceArtworkKind::Dongle => {
                    // Output jacks (x=64 y=72 6x14, x=64 y=96 6x16)
                    paint_rect(
                        window,
                        64.0,
                        72.0,
                        6.0,
                        14.0,
                        2.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        64.0,
                        96.0,
                        6.0,
                        16.0,
                        2.0,
                        accent.opacity(0.72),
                        0.0,
                        transparent_black(),
                    );
                    // Main body (x=70 y=48 164x84 rx=18)
                    paint_rect(
                        window, 70.0, 48.0, 164.0, 84.0, 18.0, art_body, 1.6, art_stroke,
                    );
                    // Glass window (x=88 y=62 128x56 rx=11)
                    paint_rect(
                        window,
                        88.0,
                        62.0,
                        128.0,
                        56.0,
                        11.0,
                        art_window,
                        1.2,
                        art_window_stroke,
                    );
                    // DAC core square (x=134 y=72 36x36 rx=8) + center LED circle (cx=152 cy=90 r=4.5)
                    paint_rect(
                        window,
                        134.0,
                        72.0,
                        36.0,
                        36.0,
                        8.0,
                        art_accent_fill,
                        1.3,
                        accent.opacity(0.58),
                    );
                    paint_circle(window, 152.0, 90.0, 4.5, accent, 0.0, transparent_black());
                    // Cubic Bezier pigtail cable: M 234 90 C 260 90 264 114 286 114
                    if let Some(p) = cached_device_path(kind, scale, 0, || {
                        let mut pb = PathBuilder::stroke(px((ss(4.5)).max(2.0)));
                        pb.move_to(point(px(lx(234.0)), px(ly(90.0))));
                        for i in 1..=20 {
                            let t = i as f32 / 20.0;
                            let mt = 1.0 - t;
                            let x = mt * mt * mt * 234.0
                                + 3.0 * mt * mt * t * 260.0
                                + 3.0 * mt * t * t * 264.0
                                + t * t * t * 286.0;
                            let y = mt * mt * mt * 90.0
                                + 3.0 * mt * mt * t * 90.0
                                + 3.0 * mt * t * t * 114.0
                                + t * t * t * 114.0;
                            pb.line_to(point(px(lx(x)), px(ly(y))));
                        }
                        pb.build().ok()
                    }) {
                        window.paint_path_at(&p, path_offset, art_detail);
                    }
                    // USB-C plug (x=284 y=105 18x18 rx=5)
                    paint_rect(
                        window, 284.0, 105.0, 18.0, 18.0, 5.0, art_body, 1.4, art_stroke,
                    );
                }
                DeviceArtworkKind::Desktop => {
                    paint_rect(
                        window, 46.0, 54.0, 268.0, 74.0, 14.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window,
                        64.0,
                        68.0,
                        108.0,
                        46.0,
                        8.0,
                        art_window,
                        1.2,
                        art_window_stroke,
                    );
                    // OLED wave curve
                    let pts = [
                        (76.0_f32, 96.0_f32),
                        (94.0, 89.0),
                        (114.0, 84.0),
                        (134.0, 91.0),
                        (148.0, 84.0),
                        (160.0, 86.0),
                    ];
                    if let Some(p) = cached_device_path(kind, scale, 0, || {
                        let mut pb = PathBuilder::stroke(px((ss(2.2)).max(1.5)));
                        for (i, &(x, y)) in pts.iter().enumerate() {
                            if i == 0 {
                                pb.move_to(point(px(lx(x)), px(ly(y))));
                            } else {
                                pb.line_to(point(px(lx(x)), px(ly(y))));
                            }
                        }
                        pb.build().ok()
                    }) {
                        window.paint_path_at(&p, path_offset, accent);
                    }
                    // Balanced & SE jacks
                    paint_circle(
                        window,
                        204.0,
                        91.0,
                        8.0,
                        transparent_black(),
                        1.6,
                        art_detail,
                    );
                    paint_circle(
                        window,
                        228.0,
                        91.0,
                        5.5,
                        transparent_black(),
                        1.5,
                        accent.opacity(0.72),
                    );
                    // Volume wheel
                    paint_circle(window, 276.0, 91.0, 21.0, art_body, 1.6, art_stroke);
                    if let Some(p) = cached_device_path(kind, scale, 1, || {
                        let mut needle = PathBuilder::stroke(px((ss(2.4)).max(1.6)));
                        needle.move_to(point(px(lx(276.0)), px(ly(91.0))));
                        needle.line_to(point(px(lx(286.0)), px(ly(81.0))));
                        needle.build().ok()
                    }) {
                        window.paint_path_at(&p, path_offset, accent);
                    }
                }
                DeviceArtworkKind::Overear => {
                    // Headband arc M 114 96 C 114 34 246 34 246 96
                    if let Some(p) = cached_device_path(kind, scale, 0, || {
                        let mut pb = PathBuilder::stroke(px((ss(7.0)).max(3.0)));
                        pb.move_to(point(px(lx(114.0)), px(ly(96.0))));
                        for i in 1..=24 {
                            let t = i as f32 / 24.0;
                            let mt = 1.0 - t;
                            let x = mt * mt * mt * 114.0
                                + 3.0 * mt * mt * t * 114.0
                                + 3.0 * mt * t * t * 246.0
                                + t * t * t * 246.0;
                            let y = mt * mt * mt * 96.0
                                + 3.0 * mt * mt * t * 34.0
                                + 3.0 * mt * t * t * 34.0
                                + t * t * t * 96.0;
                            pb.line_to(point(px(lx(x)), px(ly(y))));
                        }
                        pb.build().ok()
                    }) {
                        window.paint_path_at(&p, path_offset, art_detail);
                    }
                    paint_rect(
                        window, 98.0, 88.0, 32.0, 58.0, 15.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window, 230.0, 88.0, 32.0, 58.0, 15.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window,
                        106.5,
                        106.0,
                        3.0,
                        22.0,
                        1.5,
                        accent.opacity(0.82),
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        250.5,
                        106.0,
                        3.0,
                        22.0,
                        1.5,
                        accent.opacity(0.82),
                        0.0,
                        transparent_black(),
                    );
                }
                DeviceArtworkKind::Iem => {
                    // Ear-hook cables
                    for (slot, flip) in [(0u8, 1.0_f32), (1, -1.0)] {
                        let mx = |v: f32| 180.0 + (v - 180.0) * flip;
                        if let Some(p) = cached_device_path(kind, scale, slot, || {
                            let mut pb = PathBuilder::stroke(px((ss(2.6)).max(1.5)));
                            let pts = [
                                (134.0, 72.0),
                                (116.0, 52.0),
                                (96.0, 58.0),
                                (92.0, 78.0),
                                (98.0, 108.0),
                                (106.0, 146.0),
                            ];
                            for (i, &(x, y)) in pts.iter().enumerate() {
                                if i == 0 {
                                    pb.move_to(point(px(lx(mx(x))), px(ly(y))));
                                } else {
                                    pb.line_to(point(px(lx(mx(x))), px(ly(y))));
                                }
                            }
                            pb.build().ok()
                        }) {
                            window.paint_path_at(&p, path_offset, art_detail);
                        }
                    }
                    // Left & right ergonomic shells
                    paint_rect(
                        window, 114.0, 68.0, 48.0, 56.0, 22.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window, 198.0, 68.0, 48.0, 56.0, 22.0, art_body, 1.6, art_stroke,
                    );
                    // Nozzle tips & faceplate dots
                    paint_rect(
                        window,
                        160.5,
                        91.0,
                        11.0,
                        18.0,
                        5.5,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        188.5,
                        91.0,
                        11.0,
                        18.0,
                        5.5,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(
                        window,
                        136.0,
                        96.0,
                        4.5,
                        accent.opacity(0.9),
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(
                        window,
                        224.0,
                        96.0,
                        4.5,
                        accent.opacity(0.9),
                        0.0,
                        transparent_black(),
                    );
                }
                DeviceArtworkKind::Wireless => {
                    paint_rect(
                        window, 116.0, 46.0, 128.0, 92.0, 28.0, art_body, 1.6, art_stroke,
                    );
                    paint_rect(
                        window,
                        118.0,
                        81.5,
                        124.0,
                        1.4,
                        0.7,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(window, 156.0, 70.0, 10.0, art_window, 1.5, art_stroke);
                    paint_rect(
                        window,
                        153.0,
                        80.0,
                        6.0,
                        22.0,
                        3.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(window, 204.0, 70.0, 10.0, art_window, 1.5, art_stroke);
                    paint_rect(
                        window,
                        201.0,
                        80.0,
                        6.0,
                        22.0,
                        3.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(window, 180.0, 116.0, 4.0, accent, 0.0, transparent_black());
                }
                DeviceArtworkKind::System => {
                    // Acoustic waves
                    for (slot, cx_w, dir) in [(0u8, 116.0_f32, -1.0_f32), (1, 244.0, 1.0)] {
                        if let Some(p) = cached_device_path(kind, scale, slot, || {
                            let mut pb = PathBuilder::stroke(px((ss(2.0)).max(1.4)));
                            pb.move_to(point(px(lx(cx_w)), px(ly(74.0))));
                            pb.line_to(point(px(lx(cx_w + dir * 6.0)), px(ly(90.0))));
                            pb.line_to(point(px(lx(cx_w)), px(ly(106.0))));
                            pb.build().ok()
                        }) {
                            window.paint_path_at(&p, path_offset, accent.opacity(0.48));
                        }
                    }
                    paint_rect(
                        window, 136.0, 32.0, 88.0, 116.0, 18.0, art_body, 1.6, art_stroke,
                    );
                    paint_circle(
                        window,
                        180.0,
                        60.0,
                        9.0,
                        transparent_black(),
                        1.5,
                        art_detail,
                    );
                    paint_circle(
                        window,
                        180.0,
                        60.0,
                        3.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_circle(window, 180.0, 108.0, 24.0, art_window, 1.6, art_stroke);
                    paint_circle(
                        window,
                        180.0,
                        108.0,
                        9.0,
                        art_accent_fill,
                        1.6,
                        accent.opacity(0.82),
                    );
                }
                DeviceArtworkKind::Unknown => {
                    paint_rect(
                        window,
                        142.0,
                        76.0,
                        8.0,
                        28.0,
                        4.0,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        159.0,
                        60.0,
                        8.0,
                        60.0,
                        4.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        176.0,
                        48.0,
                        8.0,
                        84.0,
                        4.0,
                        accent.opacity(0.9),
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        193.0,
                        64.0,
                        8.0,
                        52.0,
                        4.0,
                        art_detail,
                        0.0,
                        transparent_black(),
                    );
                    paint_rect(
                        window,
                        210.0,
                        78.0,
                        8.0,
                        24.0,
                        4.0,
                        art_detail_soft,
                        0.0,
                        transparent_black(),
                    );
                }
            }
        },
    )
    .w(px(width_px))
    .h(px(height_px))
    .into_any_element()
}

