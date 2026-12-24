//! Predicted chart difficulty (the Melodia AI prediction), looked up by chart MD5.
//!
//! The player loads `ai_difficulty.json` once at startup and installs it here, the skin text
//! ids 40440 and 40441 and the AI LEVEL select sort read it.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// One predicted difficulty: the continuous value of the key mode's scale (its sort key) and
/// the label in the key mode's table system, such as `sl7` or `★5.3`.
#[derive(Debug, Clone, PartialEq)]
pub struct AiDifficulty {
    pub value: f32,
    pub level: String,
}

type Table = Arc<HashMap<[u8; 16], AiDifficulty>>;

fn table() -> &'static RwLock<Table> {
    static TABLE: OnceLock<RwLock<Table>> = OnceLock::new();
    TABLE.get_or_init(|| RwLock::new(Arc::default()))
}

/// Replaces the predictions.
pub fn install(predictions: HashMap<[u8; 16], AiDifficulty>) {
    if let Ok(mut current) = table().write() {
        *current = Arc::new(predictions);
    }
}

/// Adds or replaces predictions, keeping the others.
pub fn insert_many(predictions: impl IntoIterator<Item = ([u8; 16], AiDifficulty)>) {
    if let Ok(mut current) = table().write() {
        let mut next = HashMap::clone(&current);
        next.extend(predictions);
        *current = Arc::new(next);
    }
}

/// Every prediction, for saving.
pub fn snapshot() -> Arc<HashMap<[u8; 16], AiDifficulty>> {
    table().read().map(|table| Arc::clone(&table)).unwrap_or_default()
}

/// The prediction of one chart.
pub fn get(md5: &[u8; 16]) -> Option<AiDifficulty> {
    table().read().ok()?.get(md5).cloned()
}

/// The sort value of one chart, `None` without a prediction.
pub fn value(md5: &[u8; 16]) -> Option<f32> {
    table().read().ok()?.get(md5).map(|entry| entry.value)
}

/// Parses `{"<md5>": {"value": 30.2, "level": "sl6", ...}, ...}`. Malformed entries are skipped.
pub fn parse(json: &str) -> HashMap<[u8; 16], AiDifficulty> {
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(json) else {
        return HashMap::new();
    };
    map.into_iter()
        .filter_map(|(key, entry)| {
            let md5 = parse_md5(&key)?;
            let value = entry.get("value")?.as_f64()? as f32;
            let level = entry.get("level")?.as_str()?.to_string();
            Some((md5, AiDifficulty { value, level }))
        })
        .collect()
}

fn parse_md5(text: &str) -> Option<[u8; 16]> {
    if text.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_entries_and_skips_bad_ones() {
        let table = parse(
            r#"{"0123456789abcdef0123456789abcdef":{"mode":"K7","value":30.25,"level":"sl6"},
                "bad":{"value":1,"level":"x"},
                "00000000000000000000000000000001":{"value":"no","level":"x"}}"#,
        );
        assert_eq!(table.len(), 1);
        let md5 = parse_md5("0123456789abcdef0123456789abcdef").unwrap();
        assert_eq!(table[&md5], AiDifficulty { value: 30.25, level: "sl6".into() });
    }
}
