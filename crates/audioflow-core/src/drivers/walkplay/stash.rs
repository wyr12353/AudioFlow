use super::*;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EqBypassStashEntry {
    pub(super) muted: bool,
    pub(super) global_gain_db: f32,
    pub(super) bands: Vec<PeqBand>,
}

/// Current on-disk stash format. Older builds wrote a bare
/// `HashMap<String, EqBypassStashEntry>` with no version marker, which is why
/// legacy flat entries may still carry a stale preamp cut.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct EqBypassStashFile {
    version: u32,
    entries: HashMap<String, EqBypassStashEntry>,
}

const EQ_BYPASS_STASH_VERSION: u32 = 2;

pub(super) fn stash_file_path() -> std::path::PathBuf {
    storage::app_data_dir().join("eq_bypass_stash.json")
}

/// Heals entries written by older builds that cached a stale preamp cut (e.g.
/// -12 dB) next to a flat curve. Entries saved in the current format are never
/// healed, so a deliberate manual preamp on a flat curve is preserved.
pub(super) fn heal_legacy_stash(map: &mut HashMap<String, EqBypassStashEntry>) {
    for entry in map.values_mut() {
        let gain = sanitize_cached_preamp(entry.global_gain_db, &entry.bands);
        if (gain - entry.global_gain_db).abs() > 0.001 {
            entry.global_gain_db = gain;
        }
    }
}

/// Parses the stash and migrates legacy data. Returns `None` for malformed
/// files so loading does not immediately replace them with an empty map.
pub(super) fn parse_and_migrate_stash(
    raw: &str,
) -> Option<(HashMap<String, EqBypassStashEntry>, bool)> {
    if let Ok(file) = serde_json::from_str::<EqBypassStashFile>(raw) {
        let mut map = file.entries;
        let needs_save = file.version < EQ_BYPASS_STASH_VERSION;
        if needs_save {
            heal_legacy_stash(&mut map);
        }
        return Some((map, needs_save));
    }

    let mut map = serde_json::from_str::<HashMap<String, EqBypassStashEntry>>(raw).ok()?;
    heal_legacy_stash(&mut map);
    Some((map, true))
}

pub(super) fn serialize_stash_json(map: &HashMap<String, EqBypassStashEntry>) -> Option<String> {
    serde_json::to_string_pretty(&EqBypassStashFile {
        version: EQ_BYPASS_STASH_VERSION,
        entries: map.clone(),
    })
    .ok()
}

pub(super) fn load_eq_bypass_stash() -> HashMap<String, EqBypassStashEntry> {
    if cfg!(test) {
        return HashMap::new();
    }
    let path = stash_file_path();
    let Some(raw) = std::fs::read_to_string(&path).ok() else {
        return HashMap::new();
    };
    let Some((map, needs_save)) = parse_and_migrate_stash(&raw) else {
        return HashMap::new();
    };
    if needs_save {
        // Rewrite once in the current format so future launches never touch
        // legitimate manual preamp values on flat curves.
        save_eq_bypass_stash(&map);
    }
    map
}

pub(super) fn save_eq_bypass_stash(map: &HashMap<String, EqBypassStashEntry>) {
    if cfg!(test) {
        return;
    }
    if let Some(json) = serialize_stash_json(map) {
        let _ = storage::write_atomic(&stash_file_path(), &json);
    }
}
