use std::collections::HashMap;
use std::sync::OnceLock;

use gpui_kit::SharedString;

pub const LANGUAGE_OPTIONS: &[(&str, &str)] = &[
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("en-US", "English"),
    ("ja-JP", "日本語"),
    ("ko-KR", "한국어"),
    ("de-DE", "Deutsch"),
    ("fr-FR", "Français"),
    ("es-ES", "Español"),
];

struct LocaleTables {
    by_lang: HashMap<&'static str, HashMap<String, &'static str>>,
}

fn tables() -> &'static LocaleTables {
    static TABLES: OnceLock<LocaleTables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let raw: &[(&'static str, &'static str)] = &[
            ("zh-CN", include_str!("../assets/locales/zh-CN.json")),
            ("zh-TW", include_str!("../assets/locales/zh-TW.json")),
            ("en-US", include_str!("../assets/locales/en-US.json")),
            ("ja-JP", include_str!("../assets/locales/ja-JP.json")),
            ("ko-KR", include_str!("../assets/locales/ko-KR.json")),
            ("de-DE", include_str!("../assets/locales/de-DE.json")),
            ("fr-FR", include_str!("../assets/locales/fr-FR.json")),
            ("es-ES", include_str!("../assets/locales/es-ES.json")),
        ];
        let mut by_lang = HashMap::with_capacity(raw.len());
        for &(code, json) in raw {
            let parsed: HashMap<String, String> =
                serde_json::from_str(json).expect("embedded locale JSON must be valid");
            let interned: HashMap<String, &'static str> = parsed
                .into_iter()
                .map(|(k, v)| (k, Box::leak(v.into_boxed_str()) as &'static str))
                .collect();
            by_lang.insert(code, interned);
        }
        LocaleTables { by_lang }
    })
}

/// Zero-allocation lookup returning a static `SharedString` for every known locale key.
pub fn t(lang: &str, key: &str) -> SharedString {
    let tbl = tables();
    if let Some(dict) = tbl.by_lang.get(lang) {
        if let Some(&v) = dict.get(key) {
            return SharedString::new_static(v);
        }
    }
    if let Some(dict) = tbl.by_lang.get("en-US") {
        if let Some(&v) = dict.get(key) {
            return SharedString::new_static(v);
        }
    }
    if let Some(dict) = tbl.by_lang.get("zh-CN") {
        if let Some(&v) = dict.get(key) {
            return SharedString::new_static(v);
        }
    }
    SharedString::from(key.to_string())
}

pub fn t_fmt(lang: &str, key: &str, replacements: &[(&str, &str)]) -> String {
    let mut s = t(lang, key).to_string();
    for (needle, val) in replacements {
        s = s.replace(needle, val);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_have_complete_matching_keys() {
        let tbl = tables();
        let base = tbl.by_lang.get("zh-CN").expect("zh-CN missing");
        assert!(base.len() >= 350);
        for &(code, _) in LANGUAGE_OPTIONS {
            let dict = tbl.by_lang.get(code).expect("locale missing");
            assert_eq!(
                dict.len(),
                base.len(),
                "locale {code} key count mismatch ({} vs {})",
                dict.len(),
                base.len()
            );
            for k in base.keys() {
                let val = dict
                    .get(k)
                    .unwrap_or_else(|| panic!("locale {code} missing key {k}"));
                assert!(
                    !val.trim().is_empty(),
                    "locale {code} has empty value for key {k}"
                );
            }
        }
    }

    #[test]
    fn driver_control_option_slot_and_work_mode_keys_exist_in_all_locales() {
        use crate::views::widgets::{format_control_option_label, format_extra_control_label};
        use audioflow_core::device_db::{self, ModelStatus};
        use audioflow_core::diagnostics::supported_driver_brands;
        use audioflow_core::drivers::DriverRegistry;
        use audioflow_core::model::{
            extra_control_label_key, DriverCapabilities, ExtraControlKind,
        };

        let tbl = tables();
        let assert_key_everywhere = |key: &str, ctx: &str| {
            assert!(!key.is_empty(), "empty label_key for {ctx}");
            for &(code, _) in LANGUAGE_OPTIONS {
                assert!(
                    tbl.by_lang.get(code).is_some_and(|d| d.contains_key(key)),
                    "locale {code} missing key '{key}' (from {ctx})"
                );
            }
        };
        let check_options = |opts: &[audioflow_core::model::ExtraControlOption], ctx: &str| {
            for o in opts {
                if let Some(k) = &o.label_key {
                    assert_key_everywhere(k, ctx);
                    for &(code, _) in LANGUAGE_OPTIONS {
                        let rendered = format_control_option_label(o, code);
                        assert!(
                            !rendered.is_empty() && !rendered.contains("{n}"),
                            "{ctx} option render failed for {code}: {rendered}"
                        );
                    }
                }
            }
        };
        let check_caps =
            |caps: &DriverCapabilities,
             label_keys: &mut std::collections::BTreeSet<String>,
             wm_keys: &mut std::collections::BTreeSet<String>| {
                for spec in &caps.extra_controls {
                    assert_eq!(
                        spec.label_key,
                        extra_control_label_key(&spec.key),
                        "unexpected label_key for control {}",
                        spec.key
                    );
                    label_keys.insert(spec.label_key.clone());
                    let lbl = format_extra_control_label(spec, "fr-FR");
                    assert!(
                        !lbl.is_empty() && lbl.as_ref() != spec.key,
                        "unresolved label for {}",
                        spec.key
                    );
                    assert_key_everywhere(&spec.label_key, &spec.key);
                    if let ExtraControlKind::Select { options } = &spec.kind {
                        check_options(options, &spec.key);
                    }
                }
                check_options(&caps.peq_slots, "peq_slots");
                if let Some(wm) = &caps.dac_work_mode_labels {
                    assert_key_everywhere(&wm.ab_key, "dac_work_mode.ab");
                    assert_key_everywhere(&wm.h_key, "dac_work_mode.h");
                    wm_keys.insert(wm.ab_key.clone());
                    wm_keys.insert(wm.h_key.clone());
                }
            };

        for b in supported_driver_brands() {
            assert_key_everywhere(&b.brands_key, &format!("brands:{}", b.id));
        }
        for &(code, _) in LANGUAGE_OPTIONS {
            let s = t_fmt(code, "toastDevicesRefreshed", &[("{count}", "7")]);
            assert!(
                s.contains('7') && !s.contains("{count}"),
                "{code} toast: {s}"
            );
        }

        let registry = DriverRegistry::new();
        let db = device_db::global();
        let mut seen_labels = std::collections::BTreeSet::new();
        let mut seen_wm = std::collections::BTreeSet::new();
        for m in db.models() {
            if m.status != ModelStatus::Runtime {
                continue;
            }
            for v in &m.variants {
                let hid = device_db::synthesize_hid_for_variant(m, v);
                if let Some((_drv, caps)) = registry.match_device(&hid) {
                    check_caps(&caps, &mut seen_labels, &mut seen_wm);
                }
            }
        }

        // Non-exhaustive invariants (every collected key was already checked against all
        // 8 locale tables in `check_caps`); new controls do not need list maintenance.
        assert!(
            seen_labels.len() >= 40,
            "expected broad extra-control coverage from catalog probes, got {}",
            seen_labels.len()
        );
        for must_see in ["extraHwVolume", "extraHardwareMute", "extraDigitalAdcGain"] {
            assert!(seen_labels.contains(must_see), "missing expected {must_see}");
        }
        assert!(
            seen_wm.len() >= 10,
            "expected work-mode locale keys from catalog probes, got {}",
            seen_wm.len()
        );
    }

    #[test]
    fn all_referenced_i18n_keys_in_gpui_exist_in_locale_table() {
        let base = tables().by_lang.get("zh-CN").expect("zh-CN missing");
        let src_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        fn visit(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("read_dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    visit(&path, out);
                } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        visit(&src_dir, &mut files);
        let mut missing = Vec::new();
        for file in files {
            let content = std::fs::read_to_string(&file).expect("read rs");
            for needle in [
                "t(lang, \"",
                "t(&lang, \"",
                "t(this.lang(), \"",
                "t(self.lang(), \"",
                "t_fmt(lang, \"",
                "t_fmt(self.lang(), \"",
            ] {
                let mut rest = content.as_str();
                while let Some(pos) = rest.find(needle) {
                    rest = &rest[pos + needle.len()..];
                    if let Some(end) = rest.find('"') {
                        let key = &rest[..end];
                        if !base.contains_key(key) {
                            missing.push(format!("{}: {key}", file.display()));
                        }
                    }
                }
            }
        }
        assert!(
            missing.is_empty(),
            "Missing i18n keys referenced in GPUI code:\n{}",
            missing.join("\n")
        );
    }
}
