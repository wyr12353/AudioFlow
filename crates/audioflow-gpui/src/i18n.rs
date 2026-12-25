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

pub fn is_chinese_lang(lang: &str) -> bool {
    matches!(lang, "zh-CN" | "zh-TW")
}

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

pub fn t_refresh_success(lang: &str, count: usize) -> String {
    match lang {
        "zh-CN" => format!("已刷新设备列表（检测到 {count} 台设备）"),
        "zh-TW" => format!("已重新整理裝置清單（偵測到 {count} 台裝置）"),
        "ja-JP" => format!("デバイス一覧を更新しました（{count} 台検出）"),
        "ko-KR" => format!("장치 목록을 새로 고쳤습니다 ({count}대 감지)"),
        "de-DE" => format!("Geräteliste aktualisiert ({count} Geräte)"),
        "fr-FR" => format!("Liste des appareils actualisée ({count} appareils)"),
        "es-ES" => format!("Lista de dispositivos actualizada ({count} dispositivos)"),
        _ => format!("Device list refreshed ({count} devices)"),
    }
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
