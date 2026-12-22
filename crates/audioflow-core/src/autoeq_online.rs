//! Online AutoEQ library (jaakkopasanen/AutoEq) with local offline cache & ETag incremental sync.
//!
//! Fetches `results/INDEX.md` (~8,800+ headphones & IEMs) from GitHub raw CDN using WinHTTP
//! (zero external crates), caches the parsed index locally in `<app_data_dir>/autoeq_index.json`,
//! and supports conditional `If-None-Match` (304 Not Modified) incremental updates plus per-profile
//! offline caching in `<app_data_dir>/autoeq_cache/`.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::storage;
use crate::updater;

const AUTOEQ_HOST: &str = "raw.githubusercontent.com";
const AUTOEQ_INDEX_PATH: &str = "/jaakkopasanen/AutoEq/master/results/INDEX.md";
const AUTOEQ_RESULTS_PREFIX: &str = "/jaakkopasanen/AutoEq/master/results/";
const AUTO_REFRESH_AGE_SECS: u64 = 7 * 24 * 3600;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoEqIndexEntry {
    pub name: String,
    /// URL-encoded relative directory path under `results/`, e.g. `oratory1990/in-ear/1MORE%20Quad%20Driver`
    pub rel_path: String,
    /// Source & rig metadata, e.g. `oratory1990` or `crinacle on 711`
    pub source: String,
    /// `"in-ear"` | `"over-ear"` | `"earbud"` | `"other"`
    pub form_factor: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoEqIndexCache {
    pub etag: Option<String>,
    pub updated_at: u64,
    pub entries: Vec<AutoEqIndexEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoEqSyncResult {
    pub count: usize,
    pub updated: bool,
    pub from_cache: bool,
    pub updated_at: u64,
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn index_cache_path() -> PathBuf {
    storage::app_data_dir().join("autoeq_index.json")
}

fn profile_cache_dir() -> PathBuf {
    storage::app_data_dir().join("autoeq_cache")
}

fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in input.as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn infer_form_factor(rel_path: &str) -> &'static str {
    let lower = rel_path.to_ascii_lowercase();
    if lower.contains("in-ear") {
        "in-ear"
    } else if lower.contains("over-ear") {
        "over-ear"
    } else if lower.contains("earbud") {
        "earbud"
    } else {
        "other"
    }
}

/// Parse `jaakkopasanen/AutoEq` `results/INDEX.md` lines of the form:
/// `- [Model Name](./url-encoded-path) by Source[ on Rig]`
/// Handles nested parentheses in model names such as `1MORE Aero (ANC Off)`.
pub fn parse_autoeq_index_md(md: &str) -> Vec<AutoEqIndexEntry> {
    let mut entries = Vec::new();
    for line in md.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("- [") else {
            continue;
        };
        let Some((name, after_name)) = rest.split_once("](./") else {
            continue;
        };
        let Some((rel_path, source)) = after_name.rsplit_once(") by ") else {
            continue;
        };
        let name = name.trim();
        let rel_path = rel_path.trim().trim_start_matches('/');
        let source = source.trim();
        if name.is_empty() || rel_path.is_empty() || rel_path.contains("..") {
            continue;
        }
        entries.push(AutoEqIndexEntry {
            name: name.to_string(),
            rel_path: rel_path.to_string(),
            source: source.to_string(),
            form_factor: infer_form_factor(rel_path).to_string(),
        });
    }
    entries
}

/// Build the raw GitHub path for a profile's `ParametricEQ.txt`.
pub fn build_parametric_eq_path(rel_path: &str) -> Result<String, String> {
    let clean = rel_path.trim().trim_matches('/');
    if clean.is_empty() || clean.contains("..") || clean.contains('\\') {
        return Err("Invalid AutoEQ profile path".to_string());
    }
    let model_seg = clean
        .rsplit('/')
        .next()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Invalid AutoEQ profile directory".to_string())?;
    Ok(format!(
        "{AUTOEQ_RESULTS_PREFIX}{clean}/{model_seg}%20ParametricEQ.txt"
    ))
}

pub fn load_cached_index() -> AutoEqIndexCache {
    let path = index_cache_path();
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<AutoEqIndexCache>(&raw).ok())
        .unwrap_or_default()
}

fn save_cached_index(cache: &AutoEqIndexCache) -> Result<(), String> {
    let json = serde_json::to_string(cache)
        .map_err(|e| format!("Failed to serialize AutoEQ cache: {e}"))?;
    storage::write_atomic(&index_cache_path(), &json)
}

/// Synchronize AutoEQ index with ETag incremental update.
/// - When `force == false` and local cache is fresh (< 7 days), returns cached index immediately.
/// - Otherwise sends `If-None-Match` so GitHub returns `304 Not Modified` when unchanged.
pub fn sync_index(app_version: &str, force: bool) -> Result<(AutoEqSyncResult, Vec<AutoEqIndexEntry>), String> {
    let mut cache = load_cached_index();
    let now = now_epoch_secs();

    if !force && !cache.entries.is_empty() && now.saturating_sub(cache.updated_at) < AUTO_REFRESH_AGE_SECS {
        return Ok((
            AutoEqSyncResult {
                count: cache.entries.len(),
                updated: false,
                from_cache: true,
                updated_at: cache.updated_at,
            },
            cache.entries,
        ));
    }

    let resp = match updater::https_get_text_with_etag(
        AUTOEQ_HOST,
        AUTOEQ_INDEX_PATH,
        "text/plain",
        app_version,
        cache.etag.as_deref(),
    ) {
        Ok(r) => r,
        Err(err) => {
            // Fall back cleanly to offline cache when network is unavailable
            if !cache.entries.is_empty() {
                return Ok((
                    AutoEqSyncResult {
                        count: cache.entries.len(),
                        updated: false,
                        from_cache: true,
                        updated_at: cache.updated_at,
                    },
                    cache.entries,
                ));
            }
            return Err(err);
        }
    };

    if resp.not_modified && !cache.entries.is_empty() {
        cache.updated_at = now;
        if resp.etag.is_some() {
            cache.etag = resp.etag;
        }
        let _ = save_cached_index(&cache);
        return Ok((
            AutoEqSyncResult {
                count: cache.entries.len(),
                updated: false,
                from_cache: true,
                updated_at: cache.updated_at,
            },
            cache.entries,
        ));
    }

    let entries = parse_autoeq_index_md(&resp.body);
    if entries.is_empty() {
        return Err("AutoEQ index parsed 0 entries — upstream format may have changed".to_string());
    }
    cache = AutoEqIndexCache {
        etag: resp.etag,
        updated_at: now,
        entries: entries.clone(),
    };
    save_cached_index(&cache)?;

    Ok((
        AutoEqSyncResult {
            count: entries.len(),
            updated: true,
            from_cache: false,
            updated_at: now,
        },
        entries,
    ))
}

fn source_priority(source: &str) -> i32 {
    let lc = source.to_ascii_lowercase();
    if lc.starts_with("oratory1990") {
        40
    } else if lc.starts_with("crinacle") {
        35
    } else if lc.starts_with("headphone.com") {
        25
    } else if lc.starts_with("rtings") {
        20
    } else if lc.starts_with("innerfidelity") {
        15
    } else {
        0
    }
}

/// Fast multi-token fuzzy search over the cached AutoEQ index.
pub fn search_entries(entries: &[AutoEqIndexEntry], query: &str, limit: usize) -> Vec<AutoEqIndexEntry> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();

    if tokens.is_empty() {
        // Show popular reference headphones/IEMs when query is empty
        let mut ranked: Vec<(i32, &AutoEqIndexEntry)> = entries
            .iter()
            .filter(|e| source_priority(&e.source) >= 35)
            .map(|e| (source_priority(&e.source), e))
            .collect();
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        return ranked.into_iter().take(limit).map(|(_, e)| e.clone()).collect();
    }

    let joined = tokens.join(" ");
    let contains_ascii_ci = |haystack: &str, needle_lc: &str| -> bool {
        let nb = needle_lc.as_bytes();
        let hb = haystack.as_bytes();
        nb.is_empty()
            || (nb.len() <= hb.len() && hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb)))
    };

    let mut scored: Vec<(i32, &AutoEqIndexEntry)> = Vec::new();
    for entry in entries {
        // Zero-allocation ASCII case-insensitive token prefilter across name / source / form_factor
        if !tokens.iter().all(|tok| {
            contains_ascii_ci(&entry.name, tok)
                || contains_ascii_ci(&entry.source, tok)
                || contains_ascii_ci(&entry.form_factor, tok)
        }) {
            continue;
        }
        let mut score = source_priority(&entry.source);
        if entry.name.eq_ignore_ascii_case(&joined) {
            score += 500;
        } else if entry.name.len() >= joined.len()
            && entry.name.as_bytes()[..joined.len()].eq_ignore_ascii_case(joined.as_bytes())
        {
            score += 250;
        } else if contains_ascii_ci(&entry.name, &joined) {
            score += 140;
        }
        // Prefer matches where every token hits the model name itself
        if tokens.iter().all(|tok| contains_ascii_ci(&entry.name, tok)) {
            score += 80;
        }
        // Shorter names win ties (e.g. "Sennheiser HD 600" before "Sennheiser HD 600 (worn earpads)")
        score -= (entry.name.len() as i32).min(60);
        scored.push((score, entry));
    }

    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored.into_iter().take(limit).map(|(_, e)| e.clone()).collect()
}

/// Fetch a profile's `ParametricEQ.txt`, using local disk cache when available.
pub fn fetch_profile_text(rel_path: &str, app_version: &str) -> Result<String, String> {
    let dir = profile_cache_dir();
    let cache_file = dir.join(format!("{}.txt", fnv1a_hex(rel_path)));
    if let Ok(cached) = fs::read_to_string(&cache_file) {
        if !cached.trim().is_empty() {
            return Ok(cached);
        }
    }

    let remote_path = build_parametric_eq_path(rel_path)?;
    let resp = updater::https_get_text_with_etag(
        AUTOEQ_HOST,
        &remote_path,
        "text/plain",
        app_version,
        None,
    )?;
    if resp.body.trim().is_empty() {
        return Err("Empty ParametricEQ.txt returned from AutoEQ".to_string());
    }
    let _ = fs::create_dir_all(&dir);
    let _ = storage::write_bytes_atomic(&cache_file, resp.body.as_bytes());
    prune_profile_cache(&dir, 512);
    Ok(resp.body)
}

/// Keeps the per-profile offline cache bounded so long-term use cannot grow it without limit.
/// Cached files are recreatable, so evicting the oldest entries is safe.
fn prune_profile_cache(dir: &Path, max_files: usize) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let is_txt = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("txt"));
            if !is_txt {
                return None;
            }
            let modified = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .unwrap_or(UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= max_files {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove_count = files.len() - max_files;
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_cache_pruning_keeps_the_newest_files_only() {
        let dir = std::env::temp_dir().join(format!(
            "audioflow-autoeq-prune-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).unwrap();
        for index in 0..5 {
            fs::write(dir.join(format!("cache-{index}.txt")), b"data").unwrap();
        }
        prune_profile_cache(&dir, 3);
        let remaining = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "txt"))
            .count();
        assert_eq!(remaining, 3);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn parses_index_md_including_nested_parens_and_form_factors() {
        let sample = "\
# Index
- [1MORE Aero (ANC Off)](./HypetheSonics/GRAS%20RA0045%20in-ear/1MORE%20Aero%20(ANC%20Off)) by HypetheSonics on GRAS RA0045
- [Sennheiser HD 600](./oratory1990/over-ear/Sennheiser%20HD%20600) by oratory1990
- [Moondrop Blessing 3](./crinacle/711%20in-ear/Moondrop%20Blessing%203) by crinacle on 711
- [Bad Entry](../escape/test) by evil
";
        let entries = parse_autoeq_index_md(sample);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].name, "1MORE Aero (ANC Off)");
        assert_eq!(entries[0].form_factor, "in-ear");
        assert_eq!(entries[0].source, "HypetheSonics on GRAS RA0045");
        assert_eq!(entries[1].name, "Sennheiser HD 600");
        assert_eq!(entries[1].form_factor, "over-ear");
        assert_eq!(
            build_parametric_eq_path(&entries[1].rel_path).unwrap(),
            "/jaakkopasanen/AutoEq/master/results/oratory1990/over-ear/Sennheiser%20HD%20600/Sennheiser%20HD%20600%20ParametricEQ.txt"
        );
    }

    #[test]
    fn search_ranks_exact_and_oratory_sources_first() {
        let entries = vec![
            AutoEqIndexEntry {
                name: "Sennheiser HD 600 (fresh pads)".into(),
                rel_path: "rtings/over-ear/hd600f".into(),
                source: "Rtings".into(),
                form_factor: "over-ear".into(),
            },
            AutoEqIndexEntry {
                name: "Sennheiser HD 600".into(),
                rel_path: "oratory1990/over-ear/hd600".into(),
                source: "oratory1990".into(),
                form_factor: "over-ear".into(),
            },
            AutoEqIndexEntry {
                name: "Moondrop Chu II".into(),
                rel_path: "crinacle/711%20in-ear/chu2".into(),
                source: "crinacle on 711".into(),
                form_factor: "in-ear".into(),
            },
        ];
        let res = search_entries(&entries, "hd 600", 10);
        assert_eq!(res.len(), 2);
        assert_eq!(res[0].name, "Sennheiser HD 600");
        assert_eq!(res[0].source, "oratory1990");
    }
}
