//! Internal hardware device catalog compiled from `device-db/*.json`.
//!
//! Single source of truth for concrete named hardware identities, stable `model_id`s,
//! multi-transport variants, deterministic descriptor matching, and explicit `art_kind`
//! classification. Never performs device I/O and never alters driver selection order.

use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

use serde::de::{self, Deserializer};
use serde::Deserialize;

use crate::drivers::{HidDeviceInfo, TransportKind};
use crate::model::DeviceArtworkKind;

const CATALOG_FILES: &[(&str, &str)] = &[
    (
        "walkplay.json",
        include_str!("../../../device-db/walkplay.json"),
    ),
    ("fiio.json", include_str!("../../../device-db/fiio.json")),
    (
        "moondrop.json",
        include_str!("../../../device-db/moondrop.json"),
    ),
    (
        "ktmicro_tanchjim.json",
        include_str!("../../../device-db/ktmicro_tanchjim.json"),
    ),
    (
        "shanling.json",
        include_str!("../../../device-db/shanling.json"),
    ),
    (
        "ibasso.json",
        include_str!("../../../device-db/ibasso.json"),
    ),
    (
        "desktop_dac.json",
        include_str!("../../../device-db/desktop_dac.json"),
    ),
    (
        "portable_and_bt.json",
        include_str!("../../../device-db/portable_and_bt.json"),
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HexU16(pub u16);

impl<'de> Deserialize<'de> for HexU16 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        let hex = raw
            .strip_prefix("0x")
            .or_else(|| raw.strip_prefix("0X"))
            .ok_or_else(|| {
                de::Error::custom(format!("expected 0x-prefixed hex u16, got '{raw}'"))
            })?;
        if hex.is_empty() || hex.len() > 4 {
            return Err(de::Error::custom(format!(
                "invalid hex u16 length: '{raw}'"
            )));
        }
        let val = u16::from_str_radix(hex, 16)
            .map_err(|_| de::Error::custom(format!("invalid hex u16: '{raw}'")))?;
        Ok(HexU16(val))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HexU8(pub u8);

impl<'de> Deserialize<'de> for HexU8 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        let hex = raw
            .strip_prefix("0x")
            .or_else(|| raw.strip_prefix("0X"))
            .ok_or_else(|| {
                de::Error::custom(format!("expected 0x-prefixed hex u8, got '{raw}'"))
            })?;
        if hex.is_empty() || hex.len() > 2 {
            return Err(de::Error::custom(format!("invalid hex u8 length: '{raw}'")));
        }
        let val = u8::from_str_radix(hex, 16)
            .map_err(|_| de::Error::custom(format!("invalid hex u8: '{raw}'")))?;
        Ok(HexU8(val))
    }
}

/// Fine-grained hardware product category for developer maintenance & table export.
/// Separate from `art_kind` (which selects one of the 5 built-in hardware SVG illustrations).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelCategory {
    UsbDongle,
    BtDacAmp,
    PortableDacAmp,
    BtTransmitter,
    DesktopDacAmp,
    DesktopSpeaker,
    DspCable,
    WiredDspIem,
    OverearHeadphone,
    TwsWireless,
}

impl ModelCategory {
    #[cfg(test)]
    fn is_compatible_with(self, art: ModelArtKind) -> bool {
        match self {
            ModelCategory::UsbDongle
            | ModelCategory::BtDacAmp
            | ModelCategory::PortableDacAmp
            | ModelCategory::BtTransmitter => art == ModelArtKind::Dongle,
            ModelCategory::DesktopDacAmp | ModelCategory::DesktopSpeaker => {
                art == ModelArtKind::Desktop
            }
            ModelCategory::WiredDspIem => art == ModelArtKind::Iem,
            ModelCategory::DspCable => matches!(art, ModelArtKind::Iem | ModelArtKind::Dongle),
            ModelCategory::OverearHeadphone => art == ModelArtKind::Overear,
            ModelCategory::TwsWireless => art == ModelArtKind::Wireless,
        }
    }
}

/// Hardware model artwork kinds permitted in `device-db/*.json`.
/// `system` and `unknown` are runtime fallbacks only and cannot appear in catalog records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelArtKind {
    Dongle,
    Desktop,
    Overear,
    Iem,
    Wireless,
}

impl From<ModelArtKind> for DeviceArtworkKind {
    fn from(kind: ModelArtKind) -> Self {
        match kind {
            ModelArtKind::Dongle => DeviceArtworkKind::Dongle,
            ModelArtKind::Desktop => DeviceArtworkKind::Desktop,
            ModelArtKind::Overear => DeviceArtworkKind::Overear,
            ModelArtKind::Iem => DeviceArtworkKind::Iem,
            ModelArtKind::Wireless => DeviceArtworkKind::Wireless,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelStatus {
    Runtime,
    CatalogOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportSpec {
    UsbHid,
    UsbMidi,
    UsbSerial,
    LibusbEp0,
    Spp,
    Ble,
}

impl TransportSpec {
    fn matches_transport(self, kind: TransportKind) -> bool {
        matches!(
            (self, kind),
            (TransportSpec::UsbHid, TransportKind::Hid)
                | (TransportSpec::UsbMidi, TransportKind::Midi)
                | (TransportSpec::UsbSerial, TransportKind::Serial)
                | (TransportSpec::LibusbEp0, TransportKind::LibUsb0)
                | (TransportSpec::Spp, TransportKind::BluetoothSpp)
                | (TransportSpec::Ble, TransportKind::BluetoothBle)
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationStatus {
    HardwareVerified,
    ProtocolOnly,
    Unverified,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchRule {
    #[serde(default)]
    pub vids: Vec<HexU16>,
    #[serde(default)]
    pub pids: Vec<HexU16>,
    #[serde(default)]
    pub product_exact: Vec<String>,
    #[serde(default)]
    pub product_prefix: Vec<String>,
    #[serde(default)]
    pub product_any: Vec<String>,
    #[serde(default)]
    pub product_all: Vec<String>,
    #[serde(default)]
    pub product_none: Vec<String>,
    #[serde(default)]
    pub manufacturer_or_product_any: Vec<String>,
    #[serde(default)]
    pub usage_page: Option<HexU16>,
    #[serde(default)]
    pub usage_any: Vec<HexU16>,
    #[serde(default)]
    pub report_ids: Vec<HexU8>,
    #[serde(default)]
    pub spp_uuids: Vec<String>,
    // Precomputed normalized forms, filled once at load. Without this every
    // refresh re-normalizes ~200 catalog rules for each connected device.
    #[serde(skip)]
    norm_product_exact: Vec<String>,
    #[serde(skip)]
    norm_product_prefix: Vec<String>,
    #[serde(skip)]
    norm_product_any: Vec<String>,
    #[serde(skip)]
    norm_product_all: Vec<String>,
    #[serde(skip)]
    norm_product_none: Vec<String>,
    #[serde(skip)]
    norm_manufacturer_or_product_any: Vec<String>,
}

impl MatchRule {
    fn precompute(&mut self) {
        let normalize = |values: &[String]| {
            values
                .iter()
                .map(|value| normalize_match_text(value))
                .collect::<Vec<_>>()
        };
        self.norm_product_exact = normalize(&self.product_exact);
        self.norm_product_prefix = normalize(&self.product_prefix);
        self.norm_product_any = normalize(&self.product_any);
        self.norm_product_all = normalize(&self.product_all);
        self.norm_product_none = normalize(&self.product_none);
        self.norm_manufacturer_or_product_any = normalize(&self.manufacturer_or_product_any);
    }

    fn has_positive_criterion(&self) -> bool {
        !self.vids.is_empty()
            || !self.product_exact.is_empty()
            || !self.product_prefix.is_empty()
            || !self.product_any.is_empty()
            || !self.product_all.is_empty()
            || !self.manufacturer_or_product_any.is_empty()
            || !self.spp_uuids.is_empty()
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct DeviceVariant {
    pub id: String,
    pub transport: TransportSpec,
    pub driver_id: String,
    pub peq_bands: u8,
    pub match_rules: Vec<MatchRule>,
    pub sources: Vec<String>,
    pub verification: VerificationStatus,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)]
pub struct DeviceModel {
    pub id: String,
    pub brand: String,
    pub name: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub category: ModelCategory,
    pub art_kind: ModelArtKind,
    pub status: ModelStatus,
    pub variants: Vec<DeviceVariant>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct DeviceCatalogFile {
    schema_version: u32,
    #[allow(dead_code)]
    family: String,
    models: Vec<DeviceModel>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(dead_code)]
pub struct DeviceIdentityMatch {
    pub model_id: String,
    pub canonical_name: String,
    pub art_kind: DeviceArtworkKind,
    pub driver_id: String,
    pub variant_id: String,
    pub score: u32,
}

pub struct DeviceDb {
    models: Vec<DeviceModel>,
}

/// Normalizes device strings for deterministic, punctuation/case/whitespace-insensitive matching.
pub fn normalize_match_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = true;
    for ch in raw.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Matches a normalized token/phrase against normalized haystack text.
/// Short purely-alphabetic tokens (`<= 3` chars, e.g. `"one"`, `"roo"`, `"pro"`) require
/// space/string word boundaries so `"one"` never falsely matches `"headphone"`.
fn text_matches_token(norm_haystack: &str, norm_needle: &str) -> bool {
    if norm_needle.is_empty() {
        return false;
    }
    let needs_word_boundary =
        norm_needle.len() <= 3 && norm_needle.bytes().all(|b| b.is_ascii_alphabetic());
    if !needs_word_boundary {
        return norm_haystack.contains(norm_needle);
    }
    let hb = norm_haystack.as_bytes();
    let nlen = norm_needle.len();
    let mut start = 0;
    while let Some(rel) = norm_haystack[start..].find(norm_needle) {
        let pos = start + rel;
        let left_ok = pos == 0 || hb[pos - 1] == b' ';
        let right_ok = pos + nlen == hb.len() || hb[pos + nlen] == b' ';
        if left_ok && right_ok {
            return true;
        }
        start = pos + 1;
    }
    false
}

fn evaluate_rule(
    rule: &MatchRule,
    hid: &HidDeviceInfo,
    norm_prod: &str,
    norm_mfg: &str,
) -> Option<u32> {
    if !rule.has_positive_criterion() {
        return None;
    }

    let mut score: u32 = 0;

    if !rule.vids.is_empty() {
        if !rule.vids.iter().any(|v| v.0 == hid.vid) {
            return None;
        }
        if !rule.pids.is_empty() {
            if !rule.pids.iter().any(|p| p.0 == hid.pid) {
                return None;
            }
            score += 40;
        } else {
            score += 15;
        }
    }

    if let Some(up) = rule.usage_page {
        if hid.usage_page != up.0 {
            return None;
        }
        score += 6;
    }

    if !rule.usage_any.is_empty() {
        if !rule.usage_any.iter().any(|u| u.0 == hid.usage) {
            return None;
        }
        score += 2;
    }

    if !rule.report_ids.is_empty() {
        let has_any_lists = !hid.input_report_ids.is_empty() || !hid.output_report_ids.is_empty();
        if has_any_lists {
            let ok = rule.report_ids.iter().all(|rid| {
                hid.input_report_ids.contains(&rid.0) || hid.output_report_ids.contains(&rid.0)
            });
            if !ok {
                return None;
            }
        }
        score += 4;
    }

    if !rule.spp_uuids.is_empty() {
        let uuid = hid.bt_service_uuid.as_deref()?;
        if !rule.spp_uuids.iter().any(|u| u.eq_ignore_ascii_case(uuid)) {
            return None;
        }
        score += 8;
    }

    if !rule.norm_product_none.is_empty()
        && rule
            .norm_product_none
            .iter()
            .any(|bad| text_matches_token(norm_prod, bad))
    {
        return None;
    }

    if !rule.norm_product_exact.is_empty() {
        if norm_prod.is_empty() {
            return None;
        }
        if !rule.norm_product_exact.iter().any(|cand| cand == norm_prod) {
            return None;
        }
        score += 50;
    }

    if !rule.norm_product_prefix.is_empty() {
        if norm_prod.is_empty() {
            return None;
        }
        let best_len = rule
            .norm_product_prefix
            .iter()
            .filter(|p| !p.is_empty() && norm_prod.starts_with(p.as_str()))
            .map(|p| p.len() as u32)
            .max()?;
        score += 35 + best_len;
    }

    if !rule.norm_product_all.is_empty() {
        if norm_prod.is_empty() {
            return None;
        }
        let mut total_len: u32 = 0;
        for nt in &rule.norm_product_all {
            if nt.is_empty() || !text_matches_token(norm_prod, nt) {
                return None;
            }
            total_len += nt.len() as u32;
        }
        score += 25 + (rule.norm_product_all.len() as u32 * 5) + total_len;
    }

    if !rule.norm_product_any.is_empty() {
        if norm_prod.is_empty() {
            return None;
        }
        let best_len = rule
            .norm_product_any
            .iter()
            .filter(|tok| !tok.is_empty() && text_matches_token(norm_prod, tok.as_str()))
            .map(|tok| tok.len() as u32)
            .max()?;
        score += 20 + best_len;
    }

    if !rule.norm_manufacturer_or_product_any.is_empty() {
        let best_len = rule
            .norm_manufacturer_or_product_any
            .iter()
            .filter(|tok| {
                !tok.is_empty()
                    && (text_matches_token(norm_prod, tok.as_str())
                        || text_matches_token(norm_mfg, tok.as_str()))
            })
            .map(|tok| tok.len() as u32)
            .max()?;
        score += 10 + best_len;
    }

    Some(score)
}

impl DeviceDb {
    fn from_models(mut models: Vec<DeviceModel>) -> Self {
        for model in &mut models {
            for variant in &mut model.variants {
                for rule in &mut variant.match_rules {
                    rule.precompute();
                }
            }
        }
        Self { models }
    }

    fn load_embedded() -> Result<Self, String> {
        let mut models = Vec::new();
        for &(filename, raw) in CATALOG_FILES {
            let file: DeviceCatalogFile = serde_json::from_str(raw)
                .map_err(|e| format!("Invalid device-db/{filename}: {e}"))?;
            if file.schema_version != 1 {
                return Err(format!(
                    "Unsupported schema_version {} in device-db/{filename}",
                    file.schema_version
                ));
            }
            models.extend(file.models);
        }
        Ok(Self::from_models(models))
    }

    /// All loaded catalog models (runtime and reference-only).
    pub fn models(&self) -> &[DeviceModel] {
        &self.models
    }

    /// Classifies a hardware control descriptor using deterministic specificity ranking.
    ///
    /// - Filters to `status == runtime` and matching `transport`.
    /// - When `matched_driver_id` is supplied, variants whose `driver_id` contradicts it are excluded.
    /// - If two distinct models tie for the highest specificity score, returns `None` (never picks
    ///   arbitrarily by file order).
    pub fn classify_hid(
        &self,
        hid: &HidDeviceInfo,
        matched_driver_id: Option<&str>,
    ) -> Option<DeviceIdentityMatch> {
        let norm_prod = hid
            .product
            .as_deref()
            .map(normalize_match_text)
            .unwrap_or_default();
        let norm_mfg = hid
            .manufacturer
            .as_deref()
            .map(normalize_match_text)
            .unwrap_or_default();

        // Each `DeviceModel` has a unique `id`, so track the best matching variant
        // per model inline without allocating an intermediate HashMap or cloning Strings.
        let mut best: Option<(&DeviceModel, &DeviceVariant, u32)> = None;
        let mut tied = false;

        for model in &self.models {
            if model.status != ModelStatus::Runtime {
                continue;
            }
            let mut model_best: Option<(&DeviceVariant, u32)> = None;
            for variant in &model.variants {
                if !variant.transport.matches_transport(hid.transport) {
                    continue;
                }
                if let Some(drv_id) = matched_driver_id {
                    if variant.driver_id != drv_id {
                        continue;
                    }
                }
                let best_rule_score = variant
                    .match_rules
                    .iter()
                    .filter_map(|r| evaluate_rule(r, hid, &norm_prod, &norm_mfg))
                    .max();
                if let Some(score) = best_rule_score {
                    if model_best.is_none_or(|(_, prev_score)| score > prev_score) {
                        model_best = Some((variant, score));
                    }
                }
            }
            if let Some((variant, score)) = model_best {
                match best {
                    None => {
                        best = Some((model, variant, score));
                        tied = false;
                    }
                    Some((_, _, cur_score)) if score > cur_score => {
                        best = Some((model, variant, score));
                        tied = false;
                    }
                    Some((_, _, cur_score)) if score == cur_score => {
                        tied = true;
                    }
                    _ => {}
                }
            }
        }

        if tied {
            None
        } else {
            best.map(|(model, variant, score)| DeviceIdentityMatch {
                model_id: model.id.clone(),
                canonical_name: model.name.clone(),
                art_kind: model.art_kind.into(),
                driver_id: variant.driver_id.clone(),
                variant_id: variant.id.clone(),
                score,
            })
        }
    }
}

pub fn global() -> &'static DeviceDb {
    static DB: OnceLock<DeviceDb> = OnceLock::new();
    DB.get_or_init(|| DeviceDb::load_embedded().expect("embedded device-db JSON must be valid"))
}

#[derive(Debug, Clone, Default)]
pub struct CustomDeviceDbStatus {
    pub path: String,
    pub loaded_count: usize,
    pub error: Option<String>,
}

struct CustomDbState {
    db: Option<DeviceDb>,
    status: CustomDeviceDbStatus,
}

fn custom_db_cell() -> &'static RwLock<CustomDbState> {
    static CUSTOM: OnceLock<RwLock<CustomDbState>> = OnceLock::new();
    CUSTOM.get_or_init(|| {
        let state = load_custom_db_state();
        RwLock::new(state)
    })
}

pub fn custom_device_db_path() -> PathBuf {
    crate::storage::app_data_dir().join("custom_device_db.json")
}

fn validate_custom_catalog(models: &[DeviceModel]) -> Result<(), String> {
    const MAX_CUSTOM_MODELS: usize = 512;
    const MAX_CUSTOM_VARIANTS_PER_MODEL: usize = 16;
    const MAX_CUSTOM_RULES_PER_VARIANT: usize = 32;
    if models.len() > MAX_CUSTOM_MODELS {
        return Err(format!(
            "custom_device_db.json exceeds maximum of {MAX_CUSTOM_MODELS} models"
        ));
    }
    let mut seen_ids = std::collections::HashSet::with_capacity(models.len());
    for model in models {
        let id = model.id.trim();
        if id.is_empty() {
            return Err("custom_device_db.json contains a model with an empty id".to_string());
        }
        if !seen_ids.insert(id.to_ascii_lowercase()) {
            return Err(format!(
                "custom_device_db.json contains duplicate model id '{id}'"
            ));
        }
        if model.name.trim().is_empty() {
            return Err(format!(
                "custom_device_db.json model '{id}' has an empty name"
            ));
        }
        if model.variants.is_empty() || model.variants.len() > MAX_CUSTOM_VARIANTS_PER_MODEL {
            return Err(format!(
                "custom_device_db.json model '{id}' must have 1..={MAX_CUSTOM_VARIANTS_PER_MODEL} variants"
            ));
        }
        for variant in &model.variants {
            if variant.match_rules.is_empty()
                || variant.match_rules.len() > MAX_CUSTOM_RULES_PER_VARIANT
            {
                return Err(format!(
                    "custom_device_db.json model '{id}' variant '{}' must have 1..={MAX_CUSTOM_RULES_PER_VARIANT} match_rules",
                    variant.id
                ));
            }
            for rule in &variant.match_rules {
                if !rule.has_positive_criterion() {
                    return Err(format!(
                        "custom_device_db.json model '{id}' has a match_rule with no positive criteria"
                    ));
                }
                if !rule.pids.is_empty() && rule.vids.is_empty() {
                    return Err(format!(
                        "custom_device_db.json model '{id}' specifies pids without vids"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn load_custom_db_state() -> CustomDbState {
    const MAX_CUSTOM_DB_BYTES: u64 = 4 * 1024 * 1024;
    let path = custom_device_db_path();
    let path_str = path.display().to_string();
    if !path.exists() {
        return CustomDbState {
            db: None,
            status: CustomDeviceDbStatus {
                path: path_str,
                loaded_count: 0,
                error: None,
            },
        };
    }
    let raw = match crate::storage::read_text_file_bounded(&path_str, MAX_CUSTOM_DB_BYTES) {
        Ok(text) => text,
        Err(e) => {
            return CustomDbState {
                db: None,
                status: CustomDeviceDbStatus {
                    path: path_str,
                    loaded_count: 0,
                    error: Some(format!("Failed to read custom_device_db.json: {e}")),
                },
            };
        }
    };
    match serde_json::from_str::<DeviceCatalogFile>(&raw) {
        Ok(file) if file.schema_version == 1 => {
            if let Err(err) = validate_custom_catalog(&file.models) {
                return CustomDbState {
                    db: None,
                    status: CustomDeviceDbStatus {
                        path: path_str,
                        loaded_count: 0,
                        error: Some(err),
                    },
                };
            }
            let count = file.models.len();
            CustomDbState {
                db: Some(DeviceDb::from_models(file.models)),
                status: CustomDeviceDbStatus {
                    path: path_str,
                    loaded_count: count,
                    error: None,
                },
            }
        }
        Ok(file) => CustomDbState {
            db: None,
            status: CustomDeviceDbStatus {
                path: path_str,
                loaded_count: 0,
                error: Some(format!(
                    "Unsupported schema_version {} in custom_device_db.json",
                    file.schema_version
                )),
            },
        },
        Err(e) => CustomDbState {
            db: None,
            status: CustomDeviceDbStatus {
                path: path_str,
                loaded_count: 0,
                error: Some(format!("Invalid custom_device_db.json: {e}")),
            },
        },
    }
}

pub fn custom_device_db_status() -> CustomDeviceDbStatus {
    custom_db_cell()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .status
        .clone()
}

pub fn reload_custom_device_db() -> CustomDeviceDbStatus {
    static RELOAD_LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
    let _guard = crate::state::lock_unpoison(RELOAD_LOCK.get_or_init(|| std::sync::Mutex::new(())));
    let next = load_custom_db_state();
    let status = next.status.clone();
    *custom_db_cell().write().unwrap_or_else(|e| e.into_inner()) = next;
    status
}

/// Checks custom sideloaded `custom_device_db.json` first, then the embedded catalog.
pub fn classify_hid_with_custom(
    hid: &HidDeviceInfo,
    matched_driver_id: Option<&str>,
) -> Option<DeviceIdentityMatch> {
    if let Some(custom_match) = custom_db_cell()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .db
        .as_ref()
        .and_then(|db| db.classify_hid(hid, matched_driver_id))
    {
        return Some(custom_match);
    }
    global().classify_hid(hid, matched_driver_id)
}

/// Pure Windows platform fallback when no hardware catalog entry matches:
/// - Speakers / Line-Level / S/PDIF / Digital Display outputs -> `DeviceArtworkKind::System`
/// - Everything else (including unmatched ordinary headphones/headsets) -> `DeviceArtworkKind::Unknown`
pub fn classify_windows_fallback(
    raw_endpoint_name: &str,
    form_factor: Option<u32>,
) -> DeviceArtworkKind {
    // EndpointFormFactor enum values from mmdeviceapi.h:
    // 1 = Speakers, 2 = LineLevel, 3 = Headphones, 5 = Headset,
    // 7 = DigitalAudioDisplayDevice, 8 = SPDIF, 9 = UnknownDigitalPassthrough
    if let Some(ff) = form_factor {
        return match ff {
            1 | 2 | 7 | 8 | 9 => DeviceArtworkKind::System,
            _ => DeviceArtworkKind::Unknown,
        };
    }

    // Fallback when FormFactor property is unavailable (non-Windows or virtual drivers):
    let lower = raw_endpoint_name.to_ascii_lowercase();
    if lower.contains("耳机") || lower.contains("headphone") || lower.contains("headset") {
        return DeviceArtworkKind::Unknown;
    }
    const SYSTEM_TOKENS: &[&str] = &[
        "speaker",
        "扬声器",
        "monitor",
        "display",
        "显示器",
        "hdmi",
        "s/pdif",
        "spdif",
        "optical",
        "光纤",
        "digital audio",
        "digital output",
        "数字音频",
        "数字输出",
        "line out",
        "线路输出",
        "nvidia high definition",
        "amd high definition",
    ];
    if SYSTEM_TOKENS.iter().any(|t| lower.contains(t)) {
        DeviceArtworkKind::System
    } else {
        DeviceArtworkKind::Unknown
    }
}

/// Resolves the final UI artwork kind for a Windows audio endpoint and optional matched control device.
pub fn resolve_artwork_kind(
    hid: Option<&HidDeviceInfo>,
    matched_driver_id: Option<&str>,
    raw_endpoint_name: &str,
    form_factor: Option<u32>,
) -> DeviceArtworkKind {
    resolve_device_identity(hid, matched_driver_id, raw_endpoint_name, form_factor).0
}

/// Resolves both UI artwork kind and optional canonical `"Brand Model"` name in a single catalog pass.
pub fn resolve_device_identity(
    hid: Option<&HidDeviceInfo>,
    matched_driver_id: Option<&str>,
    raw_endpoint_name: &str,
    form_factor: Option<u32>,
) -> (DeviceArtworkKind, Option<String>) {
    if let Some(h) = hid {
        if let Some(identity) = classify_hid_with_custom(h, matched_driver_id) {
            return (identity.art_kind, Some(identity.canonical_name));
        }
        // Matched hardware control device not explicitly cataloged (e.g. unnamed WalkPlay OEM PID)
        return (DeviceArtworkKind::Unknown, None);
    }
    (
        classify_windows_fallback(raw_endpoint_name, form_factor),
        None,
    )
}

fn lookup_unconditional_model_by_vid_pid(vid: u16, pid: u16) -> Option<&'static DeviceModel> {
    let db = global();
    let mut matched: Option<(&'static DeviceModel, bool)> = None;
    for model in &db.models {
        if model.status != ModelStatus::Runtime {
            continue;
        }
        let mut mentions_vid_pid = false;
        let mut has_unconditional_vid_pid = false;
        for v in &model.variants {
            for r in &v.match_rules {
                if r.vids.iter().any(|x| x.0 == vid) && r.pids.iter().any(|p| p.0 == pid) {
                    mentions_vid_pid = true;
                    let has_name_qualifier = !r.product_exact.is_empty()
                        || !r.product_prefix.is_empty()
                        || !r.product_any.is_empty()
                        || !r.product_all.is_empty()
                        || !r.manufacturer_or_product_any.is_empty();
                    if !has_name_qualifier {
                        has_unconditional_vid_pid = true;
                    }
                }
            }
        }
        if mentions_vid_pid {
            match matched {
                None => matched = Some((model, has_unconditional_vid_pid)),
                Some((prev, prev_uncond)) if prev.id == model.id => {
                    if has_unconditional_vid_pid && !prev_uncond {
                        matched = Some((model, true));
                    }
                }
                Some(_) => return None,
            }
        }
    }
    matched.and_then(|(model, unconditional)| unconditional.then_some(model))
}

/// Looks up a unique canonical `"Brand Model"` name by USB VID:PID from the embedded catalog.
/// Returns `None` if zero or multiple distinct runtime models claim the same VID:PID pair,
/// or if the only matching rules also require product/manufacturer string qualifiers.
pub fn lookup_canonical_name_by_vid_pid(vid: u16, pid: u16) -> Option<&'static str> {
    lookup_unconditional_model_by_vid_pid(vid, pid).map(|m| m.name.as_str())
}

/// Official brand support/driver landing page (always a stable landing page, never a versioned file URL).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OfficialSupportLink {
    pub brand: &'static str,
    pub url: &'static str,
}

const OFFICIAL_BRAND_SUPPORT_LINKS: &[OfficialSupportLink] = &[
    OfficialSupportLink {
        brand: "FiiO",
        url: "https://www.fiio.com/supports",
    },
    OfficialSupportLink {
        brand: "Tanchjim",
        url: "https://tanchjim.com/",
    },
    OfficialSupportLink {
        brand: "EPZ",
        url: "https://github.com/EPZAudio/EPZ-Driver-Downloads",
    },
    OfficialSupportLink {
        brand: "Moondrop",
        url: "https://moondroplab.com/en/download",
    },
    OfficialSupportLink {
        brand: "iBasso",
        url: "https://ibasso.com/downloads/",
    },
    OfficialSupportLink {
        brand: "Shanling",
        url: "https://en.shanling.com/",
    },
    OfficialSupportLink {
        brand: "HiBy",
        url: "https://www.hiby.com/",
    },
    OfficialSupportLink {
        brand: "Topping",
        url: "https://www.toppingaudio.com/supports",
    },
    OfficialSupportLink {
        brand: "Fosi Audio",
        url: "https://fosiaudio.com/",
    },
    OfficialSupportLink {
        brand: "SMSL",
        url: "https://www.smsl-audio.com/",
    },
    OfficialSupportLink {
        brand: "RME",
        url: "https://rme-audio.de/downloads.html",
    },
    OfficialSupportLink {
        brand: "JDS Labs",
        url: "https://jdslabs.com/support/",
    },
    OfficialSupportLink {
        brand: "Qudelix",
        url: "https://www.qudelix.com/",
    },
    OfficialSupportLink {
        brand: "miniDSP",
        url: "https://www.minidsp.com/",
    },
    OfficialSupportLink {
        brand: "Khadas",
        url: "https://dl.khadas.com/products/",
    },
    OfficialSupportLink {
        brand: "Audeze",
        url: "https://www.audeze.com/",
    },
    OfficialSupportLink {
        brand: "ddHiFi",
        url: "https://www.ddhifi.com/",
    },
    OfficialSupportLink {
        brand: "DUNU",
        url: "https://www.dunu-topsound.com/",
    },
];

/// Exact-match allowlist check used by `updater::open_allowed_url`.
pub fn is_official_brand_support_url(url: &str) -> bool {
    OFFICIAL_BRAND_SUPPORT_LINKS.iter().any(|l| l.url == url)
}

/// Resolves an official support/driver landing page for a catalog brand or sub-brand alias.
pub fn official_support_link_for_brand(brand: &str) -> Option<OfficialSupportLink> {
    let norm = normalize_match_text(brand);
    let canonical = match norm.as_str() {
        "fiio" | "jadeaudio" | "jade audio" | "snowsky" => "FiiO",
        "tanchjim" => "Tanchjim",
        "epz" => "EPZ",
        "moondrop" => "Moondrop",
        "ibasso" => "iBasso",
        "shanling" | "onix" | "yba" => "Shanling",
        "hiby" => "HiBy",
        "topping" => "Topping",
        "fosi" | "fosi audio" => "Fosi Audio",
        "smsl" => "SMSL",
        "rme" => "RME",
        "jds" | "jds labs" => "JDS Labs",
        "qudelix" => "Qudelix",
        "minidsp" => "miniDSP",
        "khadas" => "Khadas",
        "audeze" => "Audeze",
        "ddhifi" => "ddHiFi",
        "dunu" => "DUNU",
        _ => return None,
    };
    OFFICIAL_BRAND_SUPPORT_LINKS
        .iter()
        .copied()
        .find(|l| l.brand == canonical)
}

/// Resolves an optional official driver/firmware support page for a connected audio device.
/// Returns `None` for generic/system/unrecognized devices so no misleading link is ever shown.
pub fn official_support_link_for_device(
    vid: Option<u16>,
    pid: Option<u16>,
    name: &str,
    manufacturer: Option<&str>,
    product: Option<&str>,
    driver_id: Option<&str>,
) -> Option<OfficialSupportLink> {
    // 1. Unambiguous catalog VID:PID -> brand
    if let (Some(v), Some(p)) = (vid, pid) {
        if let Some(model) = lookup_unconditional_model_by_vid_pid(v, p) {
            if let Some(link) = official_support_link_for_brand(&model.brand) {
                return Some(link);
            }
        }
    }

    // 2. Brand-specific driver IDs
    if let Some(drv) = driver_id {
        let brand = match drv {
            "fiio" | "fiio_ka5" | "fiio_xmos_legacy" | "fiio_serial" | "fiio_spp"
            | "fiio_ble" => Some("FiiO"),
            "tanchjim_luna" | "tanchjim_rita" | "tanchjim_mino" | "tanchjim_echo" => {
                Some("Tanchjim")
            }
            "moondrop" | "moondrop_edge" => Some("Moondrop"),
            "ibasso" => Some("iBasso"),
            "shanling" | "shanling_agen" | "shanling_bgen" | "shanling_legacy41"
            | "shanling_gaia" => Some("Shanling"),
            "hiby" => Some("HiBy"),
            "topping" => Some("Topping"),
            "fosi" => Some("Fosi Audio"),
            "smsl" => Some("SMSL"),
            "rme" => Some("RME"),
            "qudelix" | "qudelix_ble" => Some("Qudelix"),
            "minidsp" => Some("miniDSP"),
            "jds_labs" => Some("JDS Labs"),
            _ => None,
        };
        if let Some(b) = brand {
            if let Some(link) = official_support_link_for_brand(b) {
                return Some(link);
            }
        }
    }

    // 3. Brand-exclusive USB VIDs (covers non-PEQ/UAC2 models like Khadas Tone2 Pro)
    if let Some(v) = vid {
        let brand = match v {
            0x2972 => Some("FiiO"),
            0x0661 => Some("iBasso"),
            0x32BB => Some("HiBy"),
            0x2A39 => Some("RME"),
            0x3353 => Some("Khadas"),
            0x2752 => Some("miniDSP"),
            0x3329 => Some("Audeze"),
            _ => None,
        };
        if let Some(b) = brand {
            if let Some(link) = official_support_link_for_brand(b) {
                return Some(link);
            }
        }
    }

    // 4. Token match on normalized name / product / manufacturer
    const BRAND_TOKENS: &[(&str, &str)] = &[
        ("fiio", "FiiO"),
        ("jadeaudio", "FiiO"),
        ("snowsky", "FiiO"),
        ("tanchjim", "Tanchjim"),
        ("epz", "EPZ"),
        ("moondrop", "Moondrop"),
        ("ibasso", "iBasso"),
        ("shanling", "Shanling"),
        ("onix", "Shanling"),
        ("hiby", "HiBy"),
        ("topping", "Topping"),
        ("fosi", "Fosi Audio"),
        ("smsl", "SMSL"),
        ("rme", "RME"),
        ("jds labs", "JDS Labs"),
        ("qudelix", "Qudelix"),
        ("minidsp", "miniDSP"),
        ("khadas", "Khadas"),
        ("audeze", "Audeze"),
        ("ddhifi", "ddHiFi"),
        ("dunu", "DUNU"),
    ];
    for candidate in [Some(name), product, manufacturer].into_iter().flatten() {
        let norm = normalize_match_text(candidate);
        if norm.is_empty() {
            continue;
        }
        for &(tok, brand) in BRAND_TOKENS {
            if text_matches_token(&norm, tok) {
                if let Some(link) = official_support_link_for_brand(brand) {
                    return Some(link);
                }
            }
        }
    }
    None
}

/// Convert catalog `TransportSpec` into runtime `TransportKind`.
pub fn transport_spec_to_kind(t: TransportSpec) -> TransportKind {
    match t {
        TransportSpec::UsbHid => TransportKind::Hid,
        TransportSpec::UsbMidi => TransportKind::Midi,
        TransportSpec::UsbSerial => TransportKind::Serial,
        TransportSpec::LibusbEp0 => TransportKind::LibUsb0,
        TransportSpec::Spp => TransportKind::BluetoothSpp,
        TransportSpec::Ble => TransportKind::BluetoothBle,
    }
}

/// Build a representative HID descriptor from a catalog variant (used by routing & i18n tests).
pub fn synthesize_hid_for_variant(m: &DeviceModel, v: &DeviceVariant) -> HidDeviceInfo {
    let r = &v.match_rules[0];
    let transport = transport_spec_to_kind(v.transport);
    let vid = r.vids.first().map(|x| x.0).unwrap_or(0);
    let pid = r.pids.first().map(|x| x.0).unwrap_or(0x0001);

    let product = if let Some(exact) = r.product_exact.first() {
        // Preserve canonical casing from alias when available (e.g. "ECHO-B", "E.S. combo")
        m.aliases
            .iter()
            .find(|a| normalize_match_text(a) == normalize_match_text(exact))
            .cloned()
            .unwrap_or_else(|| exact.clone())
    } else if let Some(prefix) = r.product_prefix.first() {
        prefix.clone()
    } else {
        m.name.clone()
    };

    let (input_report_ids, output_report_ids, feature_report_len) = match v.driver_id.as_str() {
        "fiio" => (vec![1, 2, 7], vec![1, 2, 7], 0),
        "fosi" | "smsl" => (vec![0x01], vec![0x01], 64),
        "airoha_hid" => (vec![0x07], vec![0x06], 0),
        "qudelix" => (vec![9], vec![8], 0),
        "hiby" => (vec![5], vec![5], 0),
        "shanling" | "shanling_legacy41" => (vec![0x01, 0x03], vec![0x01, 0x03], 0),
        "shanling_bgen" | "ibasso" | "topping" | "minidsp" => (vec![0x00], vec![0x00], 0),
        "moondrop" => {
            if r.report_ids.iter().any(|x| x.0 == 0x4B) {
                (vec![0x4B], vec![0x4B], 0)
            } else {
                (vec![0x01], vec![0x01], 0)
            }
        }
        _ => {
            let ids: Vec<u8> = r.report_ids.iter().map(|x| x.0).collect();
            (ids.clone(), ids, 0)
        }
    };

    HidDeviceInfo {
        path: format!("test://{}/{}", m.id, v.id),
        transport,
        vid,
        pid,
        version: 0,
        manufacturer: Some(m.brand.clone()),
        product: Some(product),
        serial: None,
        container_id: None,
        bt_service_uuid: r.spp_uuids.first().cloned(),
        usage_page: r.usage_page.map(|u| u.0).unwrap_or(0xFF00),
        usage: r.usage_any.first().map(|u| u.0).unwrap_or(0x0001),
        input_report_len: 64,
        output_report_len: 64,
        feature_report_len,
        input_report_ids,
        output_report_ids,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::drivers::serial_io::{GAIA_SPP_UUID, NOTHING_SPP_UUID, STANDARD_SPP_UUID};
    use std::collections::HashSet;

    fn make_hid(
        transport: TransportKind,
        vid: u16,
        pid: u16,
        product: Option<&str>,
    ) -> HidDeviceInfo {
        HidDeviceInfo {
            path: "test://device".to_string(),
            transport,
            vid,
            pid,
            version: 0,
            manufacturer: None,
            product: product.map(|s| s.to_string()),
            serial: None,
            container_id: None,
            bt_service_uuid: None,
            usage_page: 0xFF00,
            usage: 0x0001,
            input_report_len: 64,
            output_report_len: 64,
            feature_report_len: 0,
            input_report_ids: vec![0x4B],
            output_report_ids: vec![0x4B],
        }
    }

    #[test]
    fn catalog_validates_schema_unique_ids_and_non_empty_rules() {
        let db = DeviceDb::load_embedded().expect("all embedded device-db JSONs must parse");
        assert!(
            db.models().len() >= 100,
            "expected >= 100 models, got {}",
            db.models().len()
        );

        let mut model_ids = HashSet::new();
        let mut hw_verified_ids = Vec::new();

        for m in db.models() {
            assert!(
                !m.id.is_empty()
                    && m.id.chars().all(|c| c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || c == '.'
                        || c == '-'),
                "invalid model id format: '{}'",
                m.id
            );
            assert!(
                model_ids.insert(m.id.as_str()),
                "duplicate model id: '{}'",
                m.id
            );
            assert!(!m.brand.trim().is_empty(), "empty brand on {}", m.id);
            assert!(!m.name.trim().is_empty(), "empty name on {}", m.id);
            assert!(
                m.category.is_compatible_with(m.art_kind),
                "category {:?} incompatible with art_kind {:?} on {}",
                m.category,
                m.art_kind,
                m.id
            );
            for alias in &m.aliases {
                assert!(!alias.trim().is_empty(), "empty alias on {}", m.id);
            }
            assert!(
                !m.variants.is_empty(),
                "model {} must have >= 1 variant",
                m.id
            );

            let mut var_ids = HashSet::new();
            for v in &m.variants {
                assert!(
                    var_ids.insert(v.id.as_str()),
                    "duplicate variant id '{}' in {}",
                    v.id,
                    m.id
                );
                assert!(
                    !v.driver_id.trim().is_empty(),
                    "empty driver_id on {}",
                    m.id
                );
                assert!(
                    v.peq_bands <= 64,
                    "unreasonable peq_bands {} on {}",
                    v.peq_bands,
                    m.id
                );
                assert!(
                    !v.sources.is_empty(),
                    "variant {}#{} must cite at least one source",
                    m.id,
                    v.id
                );
                assert!(
                    !v.match_rules.is_empty(),
                    "variant {}#{} must have >= 1 match_rule",
                    m.id,
                    v.id
                );
                if v.verification == VerificationStatus::HardwareVerified {
                    hw_verified_ids.push(m.id.as_str());
                }
                for r in &v.match_rules {
                    assert!(
                        r.has_positive_criterion(),
                        "empty match rule in {}#{}",
                        m.id,
                        v.id
                    );
                    if !r.pids.is_empty() {
                        assert!(!r.vids.is_empty(), "pids without vids in {}#{}", m.id, v.id);
                    }
                }
            }
        }

        assert_eq!(
            hw_verified_ids,
            vec!["epz.tp35-pro", "moondrop.freedsp-mini"],
            "only real-hardware verified models may be marked hardware_verified"
        );
    }

    #[test]
    fn no_ambiguous_exact_vid_pid_collisions_in_catalog() {
        let db = global();
        // Two different models must not declare identical bare (transport, driver_id, vid, pid) rules
        // without product-name qualifiers.
        let mut seen: HashMap<(TransportSpec, &str, u16, u16), &str> = HashMap::new();
        for m in db.models() {
            if m.status != ModelStatus::Runtime {
                continue;
            }
            for v in &m.variants {
                for r in &v.match_rules {
                    let has_name_qualifier = !r.product_exact.is_empty()
                        || !r.product_prefix.is_empty()
                        || !r.product_any.is_empty()
                        || !r.product_all.is_empty()
                        || !r.manufacturer_or_product_any.is_empty();
                    if has_name_qualifier || r.vids.is_empty() || r.pids.is_empty() {
                        continue;
                    }
                    for &vid in &r.vids {
                        for &pid in &r.pids {
                            let key = (v.transport, v.driver_id.as_str(), vid.0, pid.0);
                            if let Some(other) = seen.insert(key, m.id.as_str()) {
                                assert_eq!(
                                    other,
                                    m.id.as_str(),
                                    "collision on {:?} {:04X}:{:04X} between {} and {}",
                                    v.transport,
                                    vid.0,
                                    pid.0,
                                    other,
                                    m.id
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn matches_representative_models_across_all_transports_and_drivers() {
        let db = global();

        // WalkPlay USB HID (EPZ TP35 Pro + Tanchjim OLA II DSP IEM)
        let tp35 = make_hid(TransportKind::Hid, 0x3302, 0x43E6, Some("TP35Pro"));
        let hit = db.classify_hid(&tp35, Some("walkplay")).unwrap();
        assert_eq!(hit.model_id, "epz.tp35-pro");
        assert_eq!(hit.art_kind, DeviceArtworkKind::Dongle);

        let ola = make_hid(TransportKind::Hid, 0x3302, 0xC20C, Some("OLA II DSP"));
        let hit = db.classify_hid(&ola, Some("walkplay")).unwrap();
        assert_eq!(hit.model_id, "tanchjim.ola-ii-dsp");
        assert_eq!(hit.art_kind, DeviceArtworkKind::Iem);

        // FiiO USB HID (KA17 dongle vs K19 desktop vs LS-TC2 iem)
        let ka17 = make_hid(TransportKind::Hid, 0x2972, 0x0081, Some("FIIO KA17"));
        assert_eq!(
            db.classify_hid(&ka17, Some("fiio")).unwrap().art_kind,
            DeviceArtworkKind::Dongle
        );
        let k19 = make_hid(TransportKind::Hid, 0x2972, 0x0099, Some("FiiO K19"));
        assert_eq!(
            db.classify_hid(&k19, Some("fiio")).unwrap().art_kind,
            DeviceArtworkKind::Desktop
        );
        let lstc2 = make_hid(TransportKind::Hid, 0x2972, 0x0050, Some("FIIO DSP Audio"));
        assert_eq!(
            db.classify_hid(&lstc2, Some("fiio")).unwrap().model_id,
            "fiio.ls-tc2"
        );

        // Moondrop DAWN PRO2 vs WalkPlay DAWN PRO 2
        let md_dp2 = make_hid(TransportKind::Hid, 0x35D8, 0x011D, Some("DAWN PRO2"));
        assert_eq!(
            db.classify_hid(&md_dp2, Some("moondrop")).unwrap().model_id,
            "moondrop.dawn-pro2"
        );
        let wp_dp2 = make_hid(TransportKind::Hid, 0x3302, 0x43DF, Some("DAWN PRO 2"));
        assert_eq!(
            db.classify_hid(&wp_dp2, Some("walkplay")).unwrap().model_id,
            "moondrop.dawn-pro-2-walkplay"
        );

        // KT Micro (Moondrop Old Fashioned overear vs Tanchjim ZERO DSP vs ZERO ULTIMA)
        let old_f = make_hid(TransportKind::Hid, 0x35D8, 0x0122, Some("Old Fashioned"));
        let hit = db.classify_hid(&old_f, Some("ktmicro")).unwrap();
        assert_eq!(hit.model_id, "moondrop.old-fashioned");
        assert_eq!(hit.art_kind, DeviceArtworkKind::Overear);

        let zero = make_hid(
            TransportKind::Hid,
            0x31B2,
            0x0111,
            Some("Tanchjim ZERO DSP"),
        );
        assert_eq!(
            db.classify_hid(&zero, Some("ktmicro")).unwrap().model_id,
            "tanchjim.zero-dsp"
        );
        let zero_u = make_hid(TransportKind::Hid, 0x31B2, 0x0113, Some("ZERO ULTIMA"));
        assert_eq!(
            db.classify_hid(&zero_u, Some("ktmicro")).unwrap().model_id,
            "tanchjim.zero-ultima"
        );

        // Topping & Fosi & miniDSP & HiBy
        let dx1 = make_hid(TransportKind::Hid, 0x152A, 0x8750, Some("DX1 II"));
        assert_eq!(
            db.classify_hid(&dx1, Some("topping")).unwrap().art_kind,
            DeviceArtworkKind::Desktop
        );
        let mut ds3 = make_hid(TransportKind::Hid, 0x152A, 0x889B, Some("Fosi Audio DS3"));
        // Real Fosi descriptors expose vendor Report ID 0x01, which both the driver
        // probe and the catalog rule gate require.
        ds3.input_report_ids = vec![0x01];
        ds3.output_report_ids = vec![0x01];
        assert_eq!(
            db.classify_hid(&ds3, Some("fosi")).unwrap().model_id,
            "fosi.ds3"
        );
        let flex = make_hid(TransportKind::Hid, 0x2752, 0x0055, Some("miniDSP Flex"));
        assert_eq!(
            db.classify_hid(&flex, Some("minidsp")).unwrap().art_kind,
            DeviceArtworkKind::Desktop
        );
        let mut fc6 = make_hid(TransportKind::Hid, 0x32BB, 0x000A, Some("HiBy FC6"));
        fc6.usage_page = 0xFF32;
        fc6.usage = 3;
        assert_eq!(
            db.classify_hid(&fc6, Some("hiby")).unwrap().model_id,
            "hiby.fc6"
        );

        // Qudelix USB HID vs BLE (5K vs T71)
        let q5k = make_hid(
            TransportKind::Hid,
            0x0A12,
            0x4005,
            Some("Qudelix-5K USB DAC"),
        );
        assert_eq!(
            db.classify_hid(&q5k, Some("qudelix")).unwrap().model_id,
            "qudelix.5k"
        );
        let qt71 = make_hid(TransportKind::Hid, 0x0A12, 0x4007, Some("Qudelix T71"));
        assert_eq!(
            db.classify_hid(&qt71, Some("qudelix")).unwrap().model_id,
            "qudelix.t71"
        );
        let q5k_ble = make_hid(TransportKind::BluetoothBle, 0, 0, Some("Qudelix-5K"));
        assert_eq!(
            db.classify_hid(&q5k_ble, Some("qudelix_ble"))
                .unwrap()
                .model_id,
            "qudelix.5k"
        );
        let qt71_ble = make_hid(TransportKind::BluetoothBle, 0, 0, Some("Qudelix T71"));
        assert_eq!(
            db.classify_hid(&qt71_ble, Some("qudelix_ble"))
                .unwrap()
                .model_id,
            "qudelix.t71"
        );

        // Audeze Maxwell (USB + BLE) & AKG N9 Hybrid
        let mut max_usb = make_hid(TransportKind::Hid, 0x3329, 0x4B18, Some("Maxwell Dongle"));
        // Real Airoha RACE descriptors expose OUT=6 / IN=7 (catalog rules + probe gate agree).
        max_usb.input_report_ids = vec![0x07];
        max_usb.output_report_ids = vec![0x06];
        let hit = db.classify_hid(&max_usb, Some("airoha_hid")).unwrap();
        assert_eq!(hit.model_id, "audeze.maxwell");
        assert_eq!(hit.art_kind, DeviceArtworkKind::Overear);
        let max_ble = make_hid(TransportKind::BluetoothBle, 0, 0, Some("Audeze Maxwell"));
        assert_eq!(
            db.classify_hid(&max_ble, Some("airoha_ble"))
                .unwrap()
                .model_id,
            "audeze.maxwell"
        );
        let mut akg = make_hid(TransportKind::Hid, 0x0ECB, 0x20D9, Some("AKG Dongle"));
        akg.input_report_ids = vec![0x07];
        akg.output_report_ids = vec![0x06];
        assert_eq!(
            db.classify_hid(&akg, Some("airoha_hid")).unwrap().model_id,
            "akg.n9-hybrid"
        );

        // USB-MIDI (RME ADI-2 DAC / Pro / 2/4 Pro SE)
        let rme_dac = make_hid(
            TransportKind::Midi,
            0x2A39,
            0x0071,
            Some("ADI-2 DAC (52401234)"),
        );
        assert_eq!(
            db.classify_hid(&rme_dac, Some("rme")).unwrap().model_id,
            "rme.adi-2-dac"
        );
        let rme_pro = make_hid(TransportKind::Midi, 0x2A39, 0x0072, Some("ADI-2 Pro"));
        assert_eq!(
            db.classify_hid(&rme_pro, Some("rme")).unwrap().model_id,
            "rme.adi-2-pro"
        );
        let rme_24 = make_hid(TransportKind::Midi, 0x2A39, 0x0073, Some("ADI-2/4 Pro SE"));
        assert_eq!(
            db.classify_hid(&rme_24, Some("rme")).unwrap().model_id,
            "rme.adi-2-4-pro-se"
        );

        // USB Serial (JDS Labs Element IV & FiiO USB Serial)
        let jds = make_hid(TransportKind::Serial, 0x152A, 0x88FA, Some("Element IV"));
        let hit = db.classify_hid(&jds, Some("jds_labs")).unwrap();
        assert_eq!(hit.model_id, "jdslabs.element-iv");
        assert_eq!(hit.art_kind, DeviceArtworkKind::Desktop);

        let fiio_ser = make_hid(
            TransportKind::Serial,
            0x1A86,
            0x55D3,
            Some("FiiO Audio DSP"),
        );
        assert_eq!(
            db.classify_hid(&fiio_ser, Some("fiio_serial"))
                .unwrap()
                .model_id,
            "fiio.usb-audio-dsp-serial"
        );

        // libusb0 (Tanchjim LUNA AT + Yunji 43198 Pro)
        let luna_at = make_hid(
            TransportKind::LibUsb0,
            0x2FC6,
            0xF0F0,
            Some("TANCHJIM-LUNA AT"),
        );
        assert_eq!(
            db.classify_hid(&luna_at, Some("tanchjim_luna"))
                .unwrap()
                .model_id,
            "tanchjim.luna-at"
        );
        let yj_pro = make_hid(
            TransportKind::LibUsb0,
            0x2FC6,
            0xF0FC,
            Some("YUNJI43198PRO"),
        );
        let hit = db.classify_hid(&yj_pro, Some("yunji_xuanrun")).unwrap();
        assert_eq!(hit.model_id, "yunji.43198-pro");
        assert_eq!(hit.art_kind, DeviceArtworkKind::Dongle);

        // Bluetooth SPP (Nothing, EarFun, Edifier, FiiO EH11, Shanling BA1/MW200, Tanchjim ECHO)
        let mut nothing = make_hid(
            TransportKind::BluetoothSpp,
            0,
            0,
            Some("Nothing Headphone (1)"),
        );
        nothing.bt_service_uuid = Some(NOTHING_SPP_UUID.to_string());
        let hit = db.classify_hid(&nothing, Some("nothing_spp")).unwrap();
        assert_eq!(hit.model_id, "nothing.headphone-1");
        assert_eq!(hit.art_kind, DeviceArtworkKind::Overear);

        let mut ba1 = make_hid(TransportKind::BluetoothSpp, 0, 0, Some("Shanling BA1"));
        ba1.bt_service_uuid = Some(GAIA_SPP_UUID.to_string());
        let hit = db.classify_hid(&ba1, Some("shanling_gaia")).unwrap();
        assert_eq!(hit.model_id, "shanling.ba1");
        assert_eq!(hit.art_kind, DeviceArtworkKind::Desktop);

        let mut mw200 = make_hid(TransportKind::BluetoothSpp, 0, 0, Some("Shanling MW200"));
        mw200.bt_service_uuid = Some(GAIA_SPP_UUID.to_string());
        assert_eq!(
            db.classify_hid(&mw200, Some("shanling_gaia"))
                .unwrap()
                .art_kind,
            DeviceArtworkKind::Wireless
        );

        let mut eh11_spp = make_hid(TransportKind::BluetoothSpp, 0, 0, Some("FiiO EH11"));
        eh11_spp.bt_service_uuid = Some(STANDARD_SPP_UUID.to_string());
        assert_eq!(
            db.classify_hid(&eh11_spp, Some("fiio_spp"))
                .unwrap()
                .model_id,
            "fiio.eh11"
        );
        let eh11_ble = make_hid(TransportKind::BluetoothBle, 0, 0, Some("FiiO EH11"));
        assert_eq!(
            db.classify_hid(&eh11_ble, Some("fiio_ble"))
                .unwrap()
                .model_id,
            "fiio.eh11"
        );
    }

    #[test]
    fn shared_xmos_20b1_301f_disambiguates_all_models_and_rejects_unnamed() {
        let db = global();
        let cases = [
            (
                TransportKind::Hid,
                "shanling",
                "Shanling EH50",
                "shanling.eh50",
                DeviceArtworkKind::Desktop,
            ),
            (
                TransportKind::Hid,
                "shanling",
                "YBA P1",
                "yba.p1",
                DeviceArtworkKind::Desktop,
            ),
            (
                TransportKind::Hid,
                "shanling_bgen",
                "Shanling EH3",
                "shanling.eh3",
                DeviceArtworkKind::Desktop,
            ),
            (
                TransportKind::Hid,
                "shanling_bgen",
                "Shanling H0",
                "shanling.h0",
                DeviceArtworkKind::Desktop,
            ),
            (
                TransportKind::Hid,
                "shanling_bgen",
                "Shanling H5",
                "shanling.h5",
                DeviceArtworkKind::Dongle,
            ),
            (
                TransportKind::Hid,
                "shanling_bgen",
                "ONIX XP1",
                "onix.xp1",
                DeviceArtworkKind::Dongle,
            ),
            (
                TransportKind::Hid,
                "shanling_bgen",
                "ONIX XP10",
                "onix.xp10",
                DeviceArtworkKind::Desktop,
            ),
            (
                TransportKind::LibUsb0,
                "shanling_agen",
                "Shanling UA1s",
                "shanling.ua1s",
                DeviceArtworkKind::Dongle,
            ),
        ];

        for (transport, drv, product, expected_id, expected_art) in cases {
            let h = make_hid(transport, 0x20B1, 0x301F, Some(product));
            let m = db
                .classify_hid(&h, Some(drv))
                .unwrap_or_else(|| panic!("expected match for {product}"));
            assert_eq!(m.model_id, expected_id);
            assert_eq!(m.art_kind, expected_art);
        }

        // Unnamed 20B1:301F must not guess any model
        let unnamed = make_hid(TransportKind::Hid, 0x20B1, 0x301F, None);
        assert!(db.classify_hid(&unnamed, Some("shanling")).is_none());
        assert_eq!(
            resolve_artwork_kind(Some(&unnamed), Some("shanling"), "Audio Device", None),
            DeviceArtworkKind::Unknown
        );
    }

    #[test]
    fn contradicting_driver_id_returns_none() {
        let db = global();
        let tp35 = make_hid(TransportKind::Hid, 0x3302, 0x43E6, Some("TP35Pro"));
        assert!(db.classify_hid(&tp35, Some("moondrop")).is_none());
    }

    #[test]
    fn tied_rules_return_none_and_never_pick_first() {
        let raw_a = r#"{
            "schema_version": 1,
            "family": "test",
            "models": [
                {
                    "id": "brand.alpha",
                    "brand": "Brand",
                    "name": "Alpha",
                    "aliases": [],
                    "category": "usb_dongle",
                    "art_kind": "dongle",
                    "status": "runtime",
                    "variants": [{
                        "id": "usb",
                        "transport": "usb_hid",
                        "driver_id": "walkplay",
                        "peq_bands": 8,
                        "match_rules": [{ "vids": ["0x1234"], "pids": ["0x5678"] }],
                        "sources": ["test#tie"],
                        "verification": "protocol_only"
                    }]
                },
                {
                    "id": "brand.beta",
                    "brand": "Brand",
                    "name": "Beta",
                    "aliases": [],
                    "category": "desktop_dac_amp",
                    "art_kind": "desktop",
                    "status": "runtime",
                    "variants": [{
                        "id": "usb",
                        "transport": "usb_hid",
                        "driver_id": "walkplay",
                        "peq_bands": 8,
                        "match_rules": [{ "vids": ["0x1234"], "pids": ["0x5678"] }],
                        "sources": ["test#tie"],
                        "verification": "protocol_only"
                    }]
                }
            ]
        }"#;
        let file: DeviceCatalogFile = serde_json::from_str(raw_a).unwrap();
        let db = DeviceDb::from_models(file.models);
        let hid = make_hid(TransportKind::Hid, 0x1234, 0x5678, Some("Ambiguous"));
        assert!(db.classify_hid(&hid, Some("walkplay")).is_none());
    }

    #[test]
    fn windows_fallback_classifies_system_outputs_and_leaves_unmatched_headphones_unknown() {
        // FormFactor-driven classification (authoritative Windows property)
        assert_eq!(
            classify_windows_fallback("Misiom-Aries Pro", Some(1)), // Speakers
            DeviceArtworkKind::System
        );
        assert_eq!(
            classify_windows_fallback("JQ24F260L (NVIDIA High Definition Audio)", Some(7)), // Display
            DeviceArtworkKind::System
        );
        assert_eq!(
            classify_windows_fallback("数字音频(S/PDIF)", Some(8)), // SPDIF
            DeviceArtworkKind::System
        );
        // Unmatched ordinary headphones / headsets fall back to Unknown (Option A)
        assert_eq!(
            classify_windows_fallback("耳机 (Realtek(R) Audio)", Some(3)), // Headphones
            DeviceArtworkKind::Unknown
        );
        assert_eq!(
            classify_windows_fallback("Headset (Generic BT)", Some(5)), // Headset
            DeviceArtworkKind::Unknown
        );

        // Name-based fallback when FormFactor is None
        assert_eq!(
            classify_windows_fallback("扬声器 (Realtek Audio)", None),
            DeviceArtworkKind::System
        );
        assert_eq!(
            classify_windows_fallback("耳机 (Generic USB Audio)", None),
            DeviceArtworkKind::Unknown
        );
    }

    #[test]
    fn short_alpha_tokens_do_not_false_match_inside_other_words() {
        let db = global();
        let h = make_hid(
            TransportKind::Hid,
            0x31B2,
            0x9999,
            Some("Tanchjim Headphone"),
        );
        // "headphone" contains "one", must NOT match tanchjim.one-dsp
        assert!(db.classify_hid(&h, Some("ktmicro")).is_none());
    }

    #[test]
    fn every_catalog_variant_matches_self_and_agrees_with_driver_registry() {
        let db = global();
        let registry = crate::drivers::DriverRegistry::new();

        for m in db.models() {
            if m.status != ModelStatus::Runtime {
                continue;
            }
            for v in &m.variants {
                let hid = synthesize_hid_for_variant(m, v);

                // 1. Catalog must uniquely match this exact model_id (no shadowing or ties)
                let identity = db.classify_hid(&hid, Some(&v.driver_id)).unwrap_or_else(|| {
                    panic!(
                        "device_db failed to classify synthesized descriptor for {}#{} (product={:?}, vid={:04X}, pid={:04X})",
                        m.id, v.id, hid.product, hid.vid, hid.pid
                    )
                });
                assert_eq!(
                    identity.model_id, m.id,
                    "device_db misclassified {}#{} as {}",
                    m.id, v.id, identity.model_id
                );

                // 2. Real DriverRegistry must route to the exact same driver_id and peq_bands
                let (drv, caps) = registry.match_device(&hid).unwrap_or_else(|| {
                    panic!(
                        "DriverRegistry did not match synthesized descriptor for {}#{} (expected driver '{}', product={:?}, vid={:04X}, pid={:04X})",
                        m.id, v.id, v.driver_id, hid.product, hid.vid, hid.pid
                    )
                });
                assert_eq!(
                    drv.id(),
                    v.driver_id,
                    "DriverRegistry routed {}#{} to '{}' instead of catalog driver '{}'",
                    m.id,
                    v.id,
                    drv.id(),
                    v.driver_id
                );
                assert_eq!(
                    caps.peq_bands, v.peq_bands,
                    "peq_bands mismatch for {}#{}: driver reports {}, catalog has {}",
                    m.id, v.id, caps.peq_bands, v.peq_bands
                );
            }
        }
    }

    #[test]
    fn mismatch_guards_and_new_protocol_routes_match_verified_specs() {
        let registry = crate::drivers::DriverRegistry::new();

        // Topping D900 (verified from home.toppingaudio.com) routes to Topping 10B PEQ / 10 slots,
        // never to 11-band legacy Topping HID.
        let mut d900 = make_hid(TransportKind::Hid, 0x152A, 0x8750, Some("TOPPING D900"));
        d900.input_report_len = 64;
        d900.output_report_len = 64;
        d900.input_report_ids = vec![0x00];
        d900.output_report_ids = vec![0x00];
        let (drv, caps) = registry
            .match_device(&d900)
            .expect("Topping D900 should match");
        assert_eq!(drv.id(), "topping");
        assert_eq!(caps.peq_bands, 10);
        assert_eq!(caps.peq_slots.len(), 10);
        assert_eq!(caps.peq_q_max, Some(15.0));

        // iBasso D18 (verified from iBassoUAC 2.3.3 APK) routes to WalkPlay iBasso Family A (10B PEQ),
        // never to 8-band generic WalkPlay fallback.
        for (pid, name) in [(0x0885u16, "D18"), (0x0886u16, "D18 7.1")] {
            let mut d18 = make_hid(TransportKind::Hid, 0x0661, pid, Some(name));
            d18.input_report_ids = vec![0x4B];
            d18.output_report_ids = vec![0x4B];
            let (drv, caps) = registry
                .match_device(&d18)
                .expect("iBasso D18 should match");
            assert_eq!(drv.id(), "walkplay");
            assert_eq!(caps.peq_bands, 10);
            assert!(caps
                .extra_controls
                .iter()
                .any(|c| c.key == "ibasso_dac_gain"));
        }

        // iBasso DC07 Ultra UAC1 must be excluded per official UacManager, while UAC2 matches ibasso (0B).
        let mut dc07u_uac1 = make_hid(
            TransportKind::Hid,
            0x2FC6,
            0xF124,
            Some("iBasso DC07 Ultra UAC1"),
        );
        dc07u_uac1.output_report_len = 8;
        dc07u_uac1.input_report_ids = vec![0x00];
        dc07u_uac1.output_report_ids = vec![0x00];
        assert!(registry.match_device(&dc07u_uac1).is_none());

        // Fosi Audio C1 & C3 route to Fosi 10-band FPS PEQ across 0x152A & 0x152B.
        for (vid, pid, name) in [
            (0x152Au16, 0x26C1u16, "Fosi Audio C1"),
            (0x152Bu16, 0x27C1u16, "Fosi StepSense C1"),
            (0x152Au16, 0x889Cu16, "Fosi Audio C3"),
            (0x152Bu16, 0x26C3u16, "Fosi Audio C3"),
        ] {
            let mut fosi = make_hid(TransportKind::Hid, vid, pid, Some(name));
            fosi.output_report_ids = vec![0x01];
            fosi.input_report_ids = vec![0x01];
            fosi.feature_report_len = 63;
            let (drv, caps) = registry
                .match_device(&fosi)
                .unwrap_or_else(|| panic!("{name} should match fosi"));
            assert_eq!(drv.id(), "fosi");
            assert_eq!(caps.peq_bands, 10);
            assert_eq!(caps.peq_slots.len(), 10);
        }

        // Unsupported Fosi models (Q8 / DA30 / K9) must NOT fall into Fosi DS3.
        for (pid, name) in [
            (0x8983u16, "Fosi Audio Q8"),
            (0x8992u16, "Fosi Audio DA30"),
            (0x889Bu16, "Fosi Audio K9"),
        ] {
            let mut fosi = make_hid(TransportKind::Hid, 0x152A, pid, Some(name));
            fosi.output_report_ids = vec![0x01];
            fosi.input_report_ids = vec![0x01];
            fosi.feature_report_len = 63;
            assert!(
                registry.match_device(&fosi).is_none(),
                "{name} should be excluded"
            );
        }
    }

    #[test]
    fn catalog_rules_agree_with_driver_probe_for_normalized_and_shared_pid_cases() {
        let registry = crate::drivers::DriverRegistry::new();
        let db = global();

        // Moondrop punctuation/space variants must route to moondrop (not generic WalkPlay)
        // and classify to the matching catalog model.
        for (product, expected_bands, expected_model) in [
            ("Echo BP", 32u8, "moondrop.echo-bp"),
            ("E S COMBO", 8, "moondrop.es-combo"),
            ("INN DECO75 DH AUDIO", 8, "moondrop.inn-deco75-dh"),
            ("DDHIFI DSP IEM MEMORY", 8, "ddhifi.dsp-iem-memory"),
        ] {
            let hid = make_hid(TransportKind::Hid, 0x3302, 0x1234, Some(product));
            let (drv, caps) = registry
                .match_device(&hid)
                .unwrap_or_else(|| panic!("{product} should match moondrop"));
            assert_eq!(drv.id(), "moondrop", "{product}");
            assert_eq!(caps.peq_bands, expected_bands, "{product}");
            assert_eq!(
                db.classify_hid(&hid, Some("moondrop")).unwrap().model_id,
                expected_model,
                "{product}"
            );
        }

        // D18 name variants including "D18Pro" agree with the catalog walkplay rule and use 10 bands.
        for name in ["iBasso D18", "D18Pro"] {
            let hid = make_hid(TransportKind::Hid, 0x0661, 0x0899, Some(name));
            let (drv, caps) = registry
                .match_device(&hid)
                .unwrap_or_else(|| panic!("{name} should match walkplay"));
            assert_eq!(drv.id(), "walkplay");
            assert_eq!(caps.peq_bands, 10, "{name}");
            assert_eq!(
                db.classify_hid(&hid, Some("walkplay")).unwrap().model_id,
                "ibasso.d18"
            );
            assert_eq!(db.classify_hid(&hid, None).unwrap().model_id, "ibasso.d18");
        }

        // DAWN PRO 2 on Moondrop VID resolves to moondrop.dawn-pro2, never the WalkPlay variant.
        let dp2 = make_hid(TransportKind::Hid, 0x35D8, 0x011D, Some("Dawn Pro 2"));
        assert_eq!(
            db.classify_hid(&dp2, None).unwrap().model_id,
            "moondrop.dawn-pro2"
        );

        // Fosi ZH1 must never hijack C3 PIDs; Fosi ZH3 rule must reject Topping-shared 152A:8750.
        let mut c3 = make_hid(TransportKind::Hid, 0x152A, 0x889C, Some("Fosi Audio C3"));
        c3.input_report_ids = vec![0x01];
        c3.output_report_ids = vec![0x01];
        c3.feature_report_len = 63;
        assert_eq!(
            db.classify_hid(&c3, Some("fosi")).unwrap().model_id,
            "fosi.c3"
        );
        let mut zh3_8750 = make_hid(TransportKind::Hid, 0x152A, 0x8750, Some("Fosi Audio ZH3"));
        zh3_8750.input_report_ids = vec![0x00];
        zh3_8750.output_report_ids = vec![0x00];
        zh3_8750.feature_report_len = 64;
        assert!(registry.match_device(&zh3_8750).is_none());
        assert!(db.classify_hid(&zh3_8750, None).is_none());

        // SMSL catalog rules require Report ID 0x01 like probe; mismatched report IDs classify None.
        let mut smsl_bad = make_hid(TransportKind::Hid, 0x152A, 0x889B, Some("SMSL D150"));
        smsl_bad.input_report_ids = vec![0x00];
        smsl_bad.output_report_ids = vec![0x00];
        smsl_bad.feature_report_len = 64;
        assert!(registry.match_device(&smsl_bad).is_none());
        assert!(db.classify_hid(&smsl_bad, None).is_none());
    }

    #[test]
    fn official_brand_support_links_resolve_known_brands_and_ignore_generic() {
        let epz = official_support_link_for_device(
            Some(0x3302),
            Some(0x43E6),
            "EPZ TP35 Pro",
            Some("TTGK"),
            Some("TP35 Pro"),
            Some("walkplay"),
        )
        .expect("EPZ TP35 Pro should resolve EPZ support link");
        assert_eq!(epz.brand, "EPZ");
        assert!(is_official_brand_support_url(epz.url));

        let ka17 = official_support_link_for_device(
            Some(0x2972),
            Some(0x0093),
            "FiiO KA17",
            None,
            None,
            Some("fiio"),
        )
        .expect("FiiO KA17 should resolve FiiO support link");
        assert_eq!(ka17.brand, "FiiO");
        assert_eq!(ka17.url, "https://www.fiio.com/supports");

        let khadas = official_support_link_for_device(
            Some(0x3353),
            Some(0xA002),
            "Tone2 Pro",
            Some("Khadas"),
            Some("Tone2 Pro"),
            None,
        )
        .expect("Khadas Tone2 Pro should resolve Khadas support link");
        assert_eq!(khadas.brand, "Khadas");

        // Sub-brands map cleanly to parent official support hubs
        assert_eq!(
            official_support_link_for_brand("Snowsky").map(|l| l.brand),
            Some("FiiO")
        );
        assert_eq!(
            official_support_link_for_brand("ONIX").map(|l| l.brand),
            Some("Shanling")
        );

        // Generic Windows speakers / unknown DACs must return None
        assert!(official_support_link_for_device(
            None,
            None,
            "Realtek High Definition Audio",
            None,
            None,
            None,
        )
        .is_none());
        assert!(!is_official_brand_support_url("https://evil.example.com/"));
    }
}
