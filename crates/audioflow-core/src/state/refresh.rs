use std::collections::{HashMap, HashSet};

use crate::audio_win;
use crate::logger;
use crate::model::{HardwareState, UnifiedDevice};
use crate::soft_eq;

use super::{lock_unpoison, AppState};

impl AppState {
    /// Re-enumerates Windows audio endpoints and pairs them with HID DAC interfaces.
    /// When `reprobe_hid` is `false`, already-connected devices reuse their cached hardware state
    /// so background Windows audio notifications never clobber an active RAM PEQ preview.
    pub fn refresh_devices_internal(
        &self,
        reprobe_hid: bool,
    ) -> Result<Vec<UnifiedDevice>, String> {
        self.refresh_devices_internal_locked(reprobe_hid)
    }

    pub(super) fn refresh_devices_internal_locked(
        &self,
        reprobe_hid: bool,
    ) -> Result<Vec<UnifiedDevice>, String> {
        let _scan_guard = lock_unpoison(&self.refresh_lock);
        if reprobe_hid {
            audio_win::invalidate_format_cache(None);
        }
        let allowed_containers = audio_win::enumerate_render_endpoint_containers();
        let (endpoints_res, hids, engine, usb_pnp_by_container) = std::thread::scope(|scope| {
            let h_ep = scope.spawn(audio_win::enumerate_render_endpoints);
            let h_ctrl = scope.spawn(|| {
                crate::drivers::enumerate_all_control_devices_for_containers(
                    allowed_containers.as_ref(),
                )
            });
            let h_eng = scope.spawn(crate::native_apo::engine_status);
            let h_pnp = scope.spawn(crate::libusb0_driver::present_usb_pnp_by_container);
            (
                h_ep.join()
                    .unwrap_or_else(|_| Err("Audio endpoint scan worker panicked".into())),
                h_ctrl.join().unwrap_or_default(),
                h_eng
                    .join()
                    .unwrap_or_else(|_| crate::native_apo::engine_status()),
                h_pnp.join().unwrap_or_default(),
            )
        });
        let endpoints = endpoints_res?;

        let initial_by_ep: HashMap<String, UnifiedDevice> = lock_unpoison(&self.devices)
            .iter()
            .map(|d| (d.endpoint_id.clone(), d.clone()))
            .collect();
        let prev_hw_by_path: HashMap<String, HardwareState> = initial_by_ep
            .values()
            .filter_map(|d| {
                let keep = !reprobe_hid
                    || d.capabilities
                        .as_ref()
                        .map(|c| c.write_only)
                        .unwrap_or(false);
                if !keep {
                    return None;
                }
                Some((
                    d.hid_path.as_ref()?.to_ascii_lowercase(),
                    d.hardware.clone()?,
                ))
            })
            .collect();

        let mut matched_hids: Vec<_> = hids
            .into_iter()
            .filter_map(|h| {
                let (drv, caps) = self.registry.match_device(&h)?;
                Some((h, drv, caps))
            })
            .collect();
        // Prefer dedicated Vendor-Defined HID usage pages (0xFF00..=0xFFFF) over shared
        // Consumer+Vendor collections (0x000C) when a single physical DAC exposes both.
        matched_hids.sort_by_key(|(h, _, _)| !(h.usage_page >= 0xFF00));

        let soft_store = lock_unpoison(&self.soft_eq_store).clone();
        let mut used_hid_paths = HashSet::new();
        let mut unified = Vec::with_capacity(endpoints.len());

        for ep in endpoints {
            let usb_pnp = ep
                .container_id
                .as_ref()
                .and_then(|cid| usb_pnp_by_container.get(cid).cloned());
            // 1. Prefer exact Windows PnP ContainerId match (1:1 physical USB device)
            let matched_idx = ep
                .container_id
                .as_deref()
                .and_then(|cid| {
                    matched_hids.iter().position(|(h, _, _)| {
                        !used_hid_paths.contains(&h.path) && h.container_id.as_deref() == Some(cid)
                    })
                })
                // 2. Fallback: product name match only when at least one side lacks a ContainerId
                //    (MIDI / Serial / Bluetooth SPP / BLE) so two distinct physical USB devices never cross-pair.
                .or_else(|| {
                    let ep_norm = clean_endpoint_name(&ep.name).to_ascii_lowercase();
                    let ep_lower = ep.name.to_ascii_lowercase();
                    matched_hids.iter().position(|(h, _, _)| {
                        if used_hid_paths.contains(&h.path) {
                            return false;
                        }
                        if ep.container_id.is_some() && h.container_id.is_some() {
                            return false;
                        }
                        let Some(prod) = h.product.as_deref() else {
                            return false;
                        };
                        let p_lower = prod.trim().to_ascii_lowercase();
                        if p_lower.len() < 3 {
                            return false;
                        }
                        // Strip trailing serial/instance parens like "ADI-2 DAC (52401234)" -> "adi-2 dac"
                        let p_base = p_lower.split('(').next().unwrap_or(&p_lower).trim();
                        ep_lower.contains(&p_lower)
                            || (!p_base.is_empty()
                                && p_base.len() >= 4
                                && ep_lower.contains(p_base))
                            || (ep_norm.len() >= 4 && p_lower.contains(&ep_norm))
                    })
                });

            let (
                vid,
                pid,
                manufacturer,
                product,
                serial,
                hid_path,
                capabilities,
                hardware,
                hardware_read_error,
                soft_eq_status,
            ) = if let Some(idx) = matched_idx {
                let (h, drv, caps) = &matched_hids[idx];
                used_hid_paths.insert(h.path.clone());
                let mut hw_read_error = None;
                let mut hw_state = prev_hw_by_path
                    .get(&h.path.to_ascii_lowercase())
                    .cloned()
                    .or_else(|| {
                        let lock = self.registry.device_lock(&h.path);
                        let _guard = lock_unpoison(&lock);
                        match drv.read_state(&h.path, caps) {
                            Ok(state) => Some(state),
                            Err(error) => {
                                logger::record(
                                    "WARN",
                                    "refresh",
                                    &format!(
                                        "{} read_state failed for {}: {error}",
                                        drv.id(),
                                        h.path
                                    ),
                                );
                                hw_read_error = Some(error);
                                None
                            }
                        }
                    });
                let mut caps = caps.clone();
                drv.refresh_capabilities(&h.path, &mut caps);
                // Hybrid 0-PEQ Hardware DAC + AudioFlow DSP Soft EQ fusion:
                // Hardware DACs with 0 hardware PEQ bands (LUNA/SPACE, Shanling UA/H/EH,
                // iBasso DC-Elite/Nunchaku, etc.) keep all hardware controls AND can mount
                // AudioFlow DSP for 1-32 band dual-channel PEQ + Soft DSP enhancements.
                let (final_caps, final_soft_status) = if caps.peq_bands == 0 {
                    let soft_status = crate::native_apo::endpoint_status(&ep.id, engine.installed);
                    if soft_status.engine_installed && soft_status.endpoint_enabled {
                        let soft_hw = soft_eq::extract_endpoint_guid(&ep.id)
                            .and_then(|g| soft_store.get(&g))
                            .map(soft_eq::entry_to_hardware_state)
                            .unwrap_or_else(soft_eq::default_hardware_state);
                        // Only merge into `hw_state` when hardware readback actually succeeded;
                        // leaving `hw_state = None` on transient read_state failure lets hotplug
                        // perform follow-up probes instead of caching an empty hardware snapshot.
                        if let Some(hw) = hw_state.as_mut() {
                            soft_eq::merge_soft_eq_into_hardware_state(hw, &soft_hw);
                        }
                        (
                            soft_eq::merge_hybrid_soft_eq_capabilities(caps.clone()),
                            Some(soft_status),
                        )
                    } else {
                        (caps.clone(), Some(soft_status))
                    }
                } else {
                    (caps.clone(), None)
                };
                (
                    Some(h.vid),
                    Some(h.pid),
                    h.manufacturer.clone(),
                    h.product.clone(),
                    h.serial.clone(),
                    Some(h.path.clone()),
                    Some(final_caps),
                    hw_state,
                    hw_read_error,
                    final_soft_status,
                )
            } else {
                let soft_status = crate::native_apo::endpoint_status(&ep.id, engine.installed);
                if soft_status.engine_installed && soft_status.endpoint_enabled {
                    let hw_state = soft_eq::extract_endpoint_guid(&ep.id)
                        .and_then(|g| soft_store.get(&g))
                        .map(soft_eq::entry_to_hardware_state)
                        .unwrap_or_else(soft_eq::default_hardware_state);
                    (
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(soft_eq::soft_eq_capabilities()),
                        Some(hw_state),
                        None,
                        Some(soft_status),
                    )
                } else {
                    (
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        None,
                        Some(soft_status),
                    )
                }
            };

            let mut hardware = hardware;
            let device_key = match (&vid, &pid, &serial) {
                (Some(v), Some(p), Some(s)) if !s.is_empty() => format!("{v:04x}:{p:04x}:{s}"),
                (Some(v), Some(p), _) => format!("{v:04x}:{p:04x}"),
                _ => ep.id.clone(),
            };
            if let (Some(ref caps), Some(ref mut hw)) = (&capabilities, &mut hardware) {
                if caps.write_only {
                    if let Some(snap) = lock_unpoison(&self.write_only_hw_cache)
                        .get(&device_key)
                        .cloned()
                    {
                        crate::storage::apply_write_only_snapshot(hw, caps, &snap);
                    }
                }
            }

            let (art_kind, catalog_name) = if let Some(idx) = matched_idx {
                let (h, drv, _) = &matched_hids[idx];
                crate::device_db::resolve_device_identity(
                    Some(h),
                    Some(drv.id()),
                    &ep.name,
                    ep.form_factor,
                )
            } else {
                crate::device_db::resolve_device_identity(None, None, &ep.name, ep.form_factor)
            };

            let fallback_name = simplify_device_name(
                &ep.name,
                vid,
                pid,
                manufacturer.as_deref(),
                product.as_deref(),
            );
            let (display_name, legacy_image_name) = match catalog_name {
                Some(canonical) if !canonical.is_empty() => {
                    let legacy = if (vid.is_none() || pid.is_none()) && canonical != fallback_name {
                        Some(fallback_name)
                    } else {
                        None
                    };
                    (canonical, legacy)
                }
                _ => (fallback_name, None),
            };

            unified.push(UnifiedDevice {
                device_key,
                endpoint_id: ep.id,
                name: display_name,
                is_default: ep.is_default,
                volume: ep.volume,
                muted: ep.muted,
                volume_known: ep.volume_known,
                current_format: ep.current_format,
                supported_formats: ep.supported_formats,
                vid,
                pid,
                manufacturer,
                product,
                serial,
                hid_path,
                capabilities,
                hardware,
                hardware_read_error,
                soft_eq_status,
                art_kind,
                legacy_image_name,
                usb_pnp,
                container_id: ep.container_id.filter(|cid| {
                    !cid.eq_ignore_ascii_case(crate::libusb0_driver::NULL_CONTAINER_GUID)
                }),
            });
        }

        // Only the short device-list swap holds the exclusive topology lock;
        // enumeration and slow USB/BLE read_state run outside it so volume and
        // PEQ operations on other endpoints are not stalled.
        let _topology_change = self.device_io.begin_topology_change();
        {
            let mut devices = lock_unpoison(&self.devices);
            // Enumeration/read_state ran outside the lock; merge in any runtime
            // fields written concurrently during that window instead of blind
            // whole-table replacement (lost-update bug).
            merge_concurrent_device_updates(&mut unified, &initial_by_ep, &devices);
            // Sort AFTER merging so a concurrent default-device change is
            // reflected in the ordering too: hardware DACs first, then
            // soft-EQ-enabled devices, then default device, then alphabetical.
            unified.sort_by(|a, b| {
                b.is_hardware_dac()
                    .cmp(&a.is_hardware_dac())
                    .then_with(|| b.is_software_eq().cmp(&a.is_software_eq()))
                    .then_with(|| b.is_default.cmp(&a.is_default))
                    .then_with(|| {
                        a.name
                            .to_ascii_lowercase()
                            .cmp(&b.name.to_ascii_lowercase())
                    })
            });
            *devices = unified.clone();
        }

        // Keep selected endpoint valid
        {
            let mut sel = lock_unpoison(&self.selected_endpoint);
            let still_exists = sel
                .as_deref()
                .map(|id| unified.iter().any(|d| d.endpoint_id == id))
                .unwrap_or(false);
            if !still_exists {
                *sel = unified.first().map(|d| d.endpoint_id.clone());
            }
        }
        drop(_topology_change);

        // Sync live Windows endpoint volumes into Dynamic Equal-Loudness snapshots
        // (startup `publish_store` runs before endpoints are enumerated, and hotplug
        // reconnects may bring an endpoint back at a different volume).
        for dev in &unified {
            if dev.uses_soft_eq_peq() && dev.volume_known {
                self.sync_soft_eq_volume(&dev.endpoint_id, dev.volume);
            }
        }

        Ok(unified)
    }
}

fn merge_concurrent_device_updates(
    unified: &mut [UnifiedDevice],
    initial: &HashMap<String, UnifiedDevice>,
    current: &[UnifiedDevice],
) {
    for dev in unified.iter_mut() {
        let Some(cur) = current.iter().find(|d| d.endpoint_id == dev.endpoint_id) else {
            continue;
        };
        let Some(init) = initial.get(&dev.endpoint_id) else {
            continue;
        };
        if cur.is_default != init.is_default {
            dev.is_default = cur.is_default;
        }
        if cur.volume != init.volume
            || cur.muted != init.muted
            || cur.volume_known != init.volume_known
        {
            dev.volume = cur.volume;
            dev.muted = cur.muted;
            dev.volume_known = cur.volume_known;
        }
        if cur.current_format != init.current_format {
            dev.current_format = cur.current_format;
            dev.supported_formats = cur.supported_formats.clone();
        }
        if cur.hardware != init.hardware {
            dev.hardware = cur.hardware.clone();
            if dev.hardware.is_some() {
                dev.hardware_read_error = None;
            }
        }
        if cur.capabilities != init.capabilities {
            dev.capabilities = cur.capabilities.clone();
        }
        if cur.soft_eq_status != init.soft_eq_status {
            dev.soft_eq_status = cur.soft_eq_status;
        }
    }
}

/// Resolves a canonical `"Brand Model"` display name by USB VID:PID, delegating to the
/// embedded `device-db` single source of truth first and keeping only minimal fallbacks
/// for VID:PID pairs that are shared or uncataloged when full descriptor matching is absent.
fn canonical_hardware_name(vid: u16, pid: u16) -> Option<&'static str> {
    crate::device_db::lookup_canonical_name_by_vid_pid(vid, pid).or(match (vid, pid) {
        (0x3302, 0x3347) => Some("NICEHCK NK1 Max"),
        (0x20B1, 0x301F) => Some("Shanling EH50"),
        (0x152A, 0x8750) => Some("Topping DX1 II"),
        _ => None,
    })
}

fn is_generic_usb_token(s: &str) -> bool {
    let lc = s.trim().to_ascii_lowercase();
    lc.is_empty()
        || matches!(
            lc.as_str(),
            "generic"
                | "ttgk"
                | "walkplay"
                | "walkplay audio"
                | "comtrue"
                | "xmos"
                | "c-media"
                | "realtek"
                | "microsoft"
                | "standard"
                | "usb"
                | "usb audio"
                | "hifi audio"
                | "audio"
                | "headphones"
                | "speakers"
                | "headset"
        )
}

fn is_windows_role_prefix(prefix: &str) -> bool {
    let lc = prefix.trim().to_ascii_lowercase();
    matches!(
        lc.as_str(),
        "耳机"
            | "扬声器"
            | "头戴式耳机"
            | "耳机麦克风"
            | "数字音频"
            | "数字音频 (s/pdif)"
            | "数字输出"
            | "线路输出"
            | "headphones"
            | "headphone"
            | "speakers"
            | "speaker"
            | "headset"
            | "headset earphone"
            | "earphone"
            | "digital audio"
            | "digital audio (s/pdif)"
            | "digital output"
            | "spdif interface"
            | "line out"
    )
}

fn polish_audio_label(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // Strip Windows USB re-enumeration duplicate numbering such as "2- " or "3- "
    if let Some((num_part, rest)) = s.split_once("- ") {
        if !num_part.is_empty()
            && num_part.len() <= 2
            && num_part.chars().all(|c| c.is_ascii_digit())
        {
            s = rest.trim().to_string();
        }
    }
    // Strip trademark clutter
    for token in ["(R)", "(TM)", "®", "™"] {
        s = s.replace(token, "");
    }
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Strips Windows endpoint role wrappers such as `耳机 (TP35Pro)` -> `TP35Pro` or
/// `扬声器 (Misiom-Aries Pro)` / `扬声器 Misiom-Aries Pro` -> `Misiom-Aries Pro`.
pub fn clean_endpoint_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Audio Output".to_string();
    }

    // Case 1: "<Role> (<Device>)" or "<Role>（<Device>）"
    let extracted = if let Some((open, close)) = [('(', ')'), ('（', '）')]
        .into_iter()
        .find(|&(o, c)| trimmed.ends_with(c) && trimmed.contains(o))
    {
        // Walk from the right to find the matching opening paren of the trailing group
        let mut depth = 0i32;
        let mut split_at = None;
        for (idx, ch) in trimmed.char_indices().rev() {
            if ch == close {
                depth += 1;
            } else if ch == open {
                depth -= 1;
                if depth == 0 {
                    split_at = Some(idx);
                    break;
                }
            }
        }
        split_at.and_then(|idx| {
            let prefix = trimmed[..idx].trim();
            let inner = trimmed[idx + open.len_utf8()..trimmed.len() - close.len_utf8()].trim();
            if is_windows_role_prefix(prefix) && !inner.is_empty() {
                Some(inner)
            } else {
                None
            }
        })
    } else {
        None
    };

    if let Some(inner) = extracted {
        let polished = polish_audio_label(inner);
        if !polished.is_empty() {
            return polished;
        }
    }

    // Case 2: "<Role> <Device>" without parentheses (e.g. "扬声器 Misiom-Aries Pro")
    if let Some((first, rest)) = trimmed.split_once(' ') {
        if is_windows_role_prefix(first) && !rest.trim().is_empty() {
            let polished = polish_audio_label(rest);
            if !polished.is_empty() {
                return polished;
            }
        }
    }

    let polished = polish_audio_label(trimmed);
    if polished.is_empty() {
        trimmed.to_string()
    } else {
        polished
    }
}

pub fn simplify_device_name(
    raw_endpoint: &str,
    vid: Option<u16>,
    pid: Option<u16>,
    manufacturer: Option<&str>,
    product: Option<&str>,
) -> String {
    if let (Some(v), Some(p)) = (vid, pid) {
        if let Some(known) = canonical_hardware_name(v, p) {
            return known.to_string();
        }
    }

    if let Some(prod_raw) = product {
        let prod = polish_audio_label(prod_raw);
        if !is_generic_usb_token(&prod) {
            if let Some(mfg_raw) = manufacturer {
                let mfg = polish_audio_label(mfg_raw);
                if !is_generic_usb_token(&mfg)
                    && !prod
                        .to_ascii_lowercase()
                        .contains(&mfg.to_ascii_lowercase())
                {
                    return format!("{mfg} {prod}");
                }
            }
            return prod;
        }
    }

    clean_endpoint_name(raw_endpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stub_device(ep: &str, volume: f32, hw_gain: Option<f32>) -> UnifiedDevice {
        UnifiedDevice {
            device_key: ep.to_string(),
            endpoint_id: ep.to_string(),
            name: ep.to_string(),
            is_default: false,
            volume,
            muted: false,
            volume_known: true,
            current_format: None,
            supported_formats: Vec::new(),
            vid: None,
            pid: None,
            manufacturer: None,
            product: None,
            serial: None,
            hid_path: None,
            capabilities: None,
            hardware: hw_gain.map(|gain| HardwareState {
                firmware_version: None,
                peq_slot: 0,
                peq_enabled: true,
                global_gain_db: gain,
                bands: Vec::new(),
                gain_mode: None,
                dac_filter: None,
                dac_work_mode: None,
                dac_balance: None,
                mic_gain_db: None,
                led_enabled: None,
                dre_enabled: None,
                depop_enabled: None,
                extra_values: Default::default(),
                dual_channel_peq: false,
                bands_right: Vec::new(),
                soft_dsp_extras: Default::default(),
            }),
            hardware_read_error: None,
            soft_eq_status: None,
            art_kind: Default::default(),
            legacy_image_name: None,
            usb_pnp: None,
            container_id: None,
        }
    }

    #[test]
    fn device_list_swap_preserves_concurrent_writes_during_scan() {
        let init_ep1 = stub_device("ep1", 0.3, Some(0.0));
        let init_ep2 = stub_device("ep2", 0.4, None);
        let initial = HashMap::from([("ep1".to_string(), init_ep1), ("ep2".to_string(), init_ep2)]);
        // Concurrent writers changed ep1 volume and ep2 hardware cache during scan.
        let mut current_ep1 = stub_device("ep1", 0.75, Some(0.0));
        current_ep1.is_default = true;
        let current = vec![current_ep1, stub_device("ep2", 0.4, Some(-6.0))];
        // Scan returned stale ep1 volume and ep1/ep2 hardware snapshots.
        let mut unified = vec![
            stub_device("ep1", 0.3, Some(0.0)),
            stub_device("ep2", 0.4, Some(0.0)),
        ];
        merge_concurrent_device_updates(&mut unified, &initial, &current);
        assert_eq!(unified[0].volume, 0.75);
        assert!(
            unified[0].is_default,
            "concurrent default-device change must survive"
        );
        assert_eq!(unified[1].hardware.as_ref().unwrap().global_gain_db, -6.0);
    }

    #[test]
    fn simplifies_known_dacs_and_windows_endpoints() {
        assert_eq!(
            simplify_device_name(
                "耳机 (TP35Pro)",
                Some(0x3302),
                Some(0x43E6),
                Some("TTGK"),
                Some("TP35 Pro")
            ),
            "EPZ TP35 Pro"
        );
        assert_eq!(
            simplify_device_name("扬声器 (Misiom-Aries Pro)", None, None, None, None),
            "Misiom-Aries Pro"
        );
        assert_eq!(
            simplify_device_name("扬声器 Misiom-Aries Pro", None, None, None, None),
            "Misiom-Aries Pro"
        );
        assert_eq!(
            simplify_device_name("耳机（TP35Pro）", None, None, None, None),
            "TP35Pro"
        );
        assert_eq!(
            simplify_device_name("Speakers (2- Realtek(R) Audio)", None, None, None, None),
            "Realtek Audio"
        );
        assert_eq!(
            simplify_device_name(
                "Headphones (FIIO KA17)",
                Some(0x2972),
                Some(0x0081),
                Some("FIIO"),
                Some("FIIO KA17")
            ),
            "FIIO KA17"
        );
        assert_eq!(
            simplify_device_name(
                "耳机 (Unknown DAC)",
                Some(0x1234),
                Some(0x5678),
                Some("Fosi Audio"),
                Some("DS3")
            ),
            "Fosi Audio DS3"
        );
    }

    #[test]
    fn device_db_matches_all_legacy_canonical_hardware_names() {
        let legacy_pairs: &[(u16, u16, &str)] = &[
            (0x3302, 0x43E6, "EPZ TP35 Pro"),
            (0x3302, 0x4316, "EPZ TP16"),
            (0x3302, 0x4383, "EPZ TP55"),
            (0x3302, 0x4325, "EPZ TP65"),
            (0x3302, 0x13D4, "EPZ TP13"),
            (0x3302, 0x4307, "Tanchjim SPACE PRO AT"),
            (0x3302, 0x4367, "Tanchjim SPACE PRO"),
            (0x3302, 0x4381, "Tanchjim SPACE II"),
            (0x3302, 0x434A, "Tanchjim LUNA II"),
            (0x3302, 0x43D4, "Tanchjim STARGATE II"),
            (0x3302, 0xF3D4, "Tanchjim STARGATE II"),
            (0x3302, 0x129D, "Tanchjim DSP M"),
            (0x3302, 0xC20C, "Tanchjim OLA II DSP"),
            (0x3302, 0xC222, "Tanchjim PINTO DSP"),
            (0x3302, 0xC226, "Tanchjim BUNNY FOR GAMING"),
            (0x3302, 0xC23C, "Tanchjim BUNNY DSP+"),
            (0x3302, 0xC22A, "Tanchjim RITA"),
            (0x3302, 0xC235, "Tanchjim RITA AT"),
            (0x2FC6, 0xF070, "Tanchjim SPACE"),
            (0x2FC6, 0xF072, "Tanchjim LUNA"),
            (0x2FC6, 0xF0F0, "Tanchjim LUNA AT"),
            (0x31B2, 0x1112, "Tanchjim BUNNY DSP"),
            (0x31B2, 0x0113, "Tanchjim ZERO ULTIMA"),
            (0x31B2, 0x1119, "Tanchjim FISSION DSP"),
            (0x31B2, 0x1121, "Tanchjim FOLA"),
            (0x31B2, 0x1124, "Tanchjim ORIGIN AT"),
            (0x31B2, 0x0101, "Tanchjim FISSION DSP"),
            (0x3302, 0x43CC, "CrinEar Protocol Max"),
            (0x3302, 0xC20F, "CrinEar Protocol Micro"),
            (0x3302, 0x39C3, "NICEHCK Octave"),
            (0x3302, 0x4322, "NICEHCK PureAural"),
            (0x3302, 0x3347, "NICEHCK NK1 Max"),
            (0x3302, 0x43DB, "ddHiFi TC44Grip"),
            (0x3302, 0x4357, "ddHiFi Memory"),
            (0x3302, 0x3DCA, "ddHiFi GS35"),
            (0x3302, 0x43E8, "TRN Black Pearl"),
            (0x3302, 0x4382, "DUNU DTC 500 X"),
            (0x3302, 0x435D, "AFUL SnowyNight Pro"),
            (0x3302, 0x44D1, "Truthear 4493S-2"),
            (0x3302, 0x44D3, "Truthear 4493S-2"),
            (0x3302, 0x43C1, "JCally JM20 Pro"),
            (0x3302, 0x12DB, "Moondrop Quark 2"),
            (0x20B1, 0x301F, "Shanling EH50"),
            (0x2E3C, 0x5745, "Shanling P1"),
            (0x2E3C, 0x5746, "Shanling P1"),
            (0x152A, 0x8750, "Topping DX1 II"),
            (0x152A, 0x88FA, "JDS Labs Element IV"),
            (0x0661, 0x0881, "iBasso Macchiato"),
            (0x0661, 0x0882, "iBasso Macchiato"),
            (0x0661, 0x0883, "iBasso DC04 Ultra"),
            (0x0661, 0x0884, "iBasso DC04 Ultra"),
            (0x2FC6, 0xF0B9, "iBasso Nunchaku"),
            (0x2FC6, 0x6011, "iBasso DC-Tonfa R2R"),
            (0x2FC6, 0xF0B7, "iBasso DC07 Pro"),
            (0x2FC6, 0xF0B5, "iBasso DC-Elite"),
            (0x262A, 0x1A0B, "iBasso Macaron"),
            (0x262A, 0x187F, "iBasso DC04 Pro"),
            (0x3329, 0x4B18, "Audeze Maxwell"),
            (0x3329, 0x4B19, "Audeze Maxwell"),
            (0x0ECB, 0x20D9, "AKG N9 Hybrid"),
            (0x32BB, 0x0004, "HiBy FC3"),
            (0x32BB, 0x0005, "HiBy FC4"),
            (0x32BB, 0x0008, "HiBy FC5"),
            (0x32BB, 0x000A, "HiBy FC6"),
            (0x2A39, 0x0071, "RME ADI-2 DAC"),
            (0x2A39, 0x0072, "RME ADI-2 Pro"),
            (0x2A39, 0x0073, "RME ADI-2/4 Pro SE"),
        ];
        let mut diffs = Vec::new();
        for &(vid, pid, expected) in legacy_pairs {
            let got = canonical_hardware_name(vid, pid);
            if got != Some(expected) {
                diffs.push(format!(
                    "{vid:04X}:{pid:04X} got={got:?} expected={expected:?}"
                ));
            }
        }
        assert!(
            diffs.is_empty(),
            "canonical name mismatches:\n{}",
            diffs.join("\n")
        );
    }
}
