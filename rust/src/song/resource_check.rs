//! 譜面が使うファイルがあるかどうかの検査結果

use std::io;

use super::resource_resolver::{Lookup, resolve_bga, resolve_sound};
use crate::gdx_json::JsonValue;
use crate::song::SongData;

/// ファイルの種類
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceType {
    Wav,
    Bmp,
    Stagefile,
    Banner,
    Backbmp,
}

impl ResourceType {
    pub const ALL: [Self; 5] = [
        Self::Wav,
        Self::Bmp,
        Self::Stagefile,
        Self::Banner,
        Self::Backbmp,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            Self::Wav => "wav",
            Self::Bmp => "bmp",
            Self::Stagefile => "stagefile",
            Self::Banner => "banner",
            Self::Backbmp => "backbmp",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.key() == key)
    }
}

/// One missing file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub kind: ResourceType,
    /// #WAV / #BMP index, or -1 for header images
    pub id: i32,
    pub name: String,
    /// sound events referring to this #WAV (0 for other types)
    pub events: i32,
    /// a file differing only in letter case exists
    pub case_only: bool,
}

/// Result of checking whether the files a chart refers to exist. Stored per
/// chart path in songdata.db (table song_resource) when anything is missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResourceCheck {
    /// Sound events (notes, hidden notes, layered notes, BG notes) with a #WAV.
    pub sound_events: i32,
    /// Sound events whose #WAV file is missing.
    pub sound_missing_events: i32,
    /// Referenced #BMP definitions.
    pub bga_refs: i32,
    /// Referenced #BMP definitions whose file is missing.
    pub bga_missing: i32,
    pub missing: Vec<Missing>,
}

impl ResourceCheck {
    /// Version of the checking rules, stored with each details row. A rule change
    /// that must re-examine existing charts should also clear
    /// [`SongData::CONTENT_RESOURCE_CHECKED`] so that the background backfill
    /// checks them again.
    pub const VERSION: i32 = 1;
    /// Upper bound of entries kept in [`missing`](Self::missing) / the files column.
    pub const MAX_ENTRIES: usize = 500;

    fn missing_of(&self, kind: ResourceType) -> impl Iterator<Item = &Missing> {
        self.missing
            .iter()
            .filter(move |missing| missing.kind == kind)
    }

    pub fn has_missing_sound(&self) -> bool {
        self.missing_of(ResourceType::Wav).next().is_some()
    }

    pub fn has_missing_bga(&self) -> bool {
        self.bga_missing > 0
    }

    pub fn has_missing_image(&self) -> bool {
        let is_file = |kind| matches!(kind, ResourceType::Wav | ResourceType::Bmp);
        self.missing.iter().any(|missing| !is_file(missing.kind))
    }

    pub fn is_complete(&self) -> bool {
        self.missing.is_empty()
    }

    /// Sound availability in per mille of sound events (1000 when there are none).
    pub fn sound_rate_permille(&self) -> i32 {
        rate_permille(self.sound_events, self.sound_missing_events)
    }

    /// BGA availability in per mille of referenced definitions (1000 when there are none).
    pub fn bga_rate_permille(&self) -> i32 {
        rate_permille(self.bga_refs, self.bga_missing)
    }

    /// Applies this result to `SongData::content` flags.
    pub fn apply_content(&self, content: i32) -> i32 {
        let flags = [
            (SongData::CONTENT_RESOURCE_CHECKED, true),
            (SongData::CONTENT_MISSING_SOUND, self.has_missing_sound()),
            (SongData::CONTENT_MISSING_BGA, self.has_missing_bga()),
            (SongData::CONTENT_MISSING_IMAGE, self.has_missing_image()),
        ];
        flags.iter().fold(
            content,
            |content, &(flag, set)| {
                if set { content | flag } else { content & !flag }
            },
        )
    }

    /// Re-resolves only the files recorded as missing. Used for charts that were
    /// not reparsed, so that files added later clear the warning.
    pub fn recheck(&self, lookup: &impl Lookup) -> io::Result<Self> {
        let mut missing = Vec::new();
        for entry in &self.missing {
            let found = match entry.kind {
                ResourceType::Wav => resolve_sound(&entry.name, lookup)?,
                ResourceType::Bmp => resolve_bga(&entry.name, lookup)?,
                _ => lookup.find(&entry.name)?,
            };
            if found.is_none() {
                missing.push(entry.clone());
            }
        }
        let mut result = Self {
            missing,
            ..self.clone()
        };
        // Entries beyond MAX_ENTRIES were not stored; keep their share of the counts.
        result.sound_missing_events = result.stored_sound_events()
            + (self.sound_missing_events - self.stored_sound_events()).max(0);
        result.bga_missing = result.stored_bga() + (self.bga_missing - self.stored_bga()).max(0);
        Ok(result)
    }

    fn stored_sound_events(&self) -> i32 {
        self.missing_of(ResourceType::Wav)
            .map(|missing| missing.events)
            .sum()
    }

    fn stored_bga(&self) -> i32 {
        self.missing_of(ResourceType::Bmp).count() as i32
    }

    /// JSON for the files column.
    pub fn to_json(&self) -> String {
        let entries: Vec<_> = self.missing.iter().map(Missing::to_json).collect();
        format!(
            "{{\"v\":{},\"missing\":[{}]}}",
            Self::VERSION,
            entries.join(",")
        )
    }

    /// A damaged column only loses the details; counts and flags stay usable.
    pub fn parse_missing(json: &str) -> Vec<Missing> {
        let Ok(root) = JsonValue::parse(json) else {
            return Vec::new();
        };
        let entries = root
            .get("missing")
            .map(JsonValue::children)
            .unwrap_or_default();
        entries.into_iter().filter_map(Missing::from_json).collect()
    }
}

impl Missing {
    fn to_json(&self) -> String {
        let mut json = format!(
            "{{\"t\":\"{}\",\"id\":{},\"name\":{}",
            self.kind.key(),
            self.id,
            json_string(&self.name)
        );
        if self.events > 0 {
            json.push_str(&format!(",\"n\":{}", self.events));
        }
        if self.case_only {
            json.push_str(",\"case\":true");
        }
        json.push('}');
        json
    }

    fn from_json(entry: &JsonValue) -> Option<Self> {
        let text = |name| {
            entry
                .get(name)
                .and_then(JsonValue::as_string)
                .unwrap_or_default()
        };
        let int = |name, default| {
            entry
                .get(name)
                .and_then(JsonValue::as_i32)
                .unwrap_or(default)
        };
        Some(Self {
            kind: ResourceType::from_key(&text("t"))?,
            id: int("id", -1),
            name: text("name"),
            events: int("n", 0),
            case_only: entry
                .get("case")
                .and_then(JsonValue::as_bool)
                .unwrap_or(false),
        })
    }
}

fn rate_permille(total: i32, missing: i32) -> i32 {
    if total <= 0 {
        return 1000;
    }
    let rate = (i64::from(total - missing) * 1000 / i64::from(total)) as i32;
    // Do not round a chart with any missing event up to 100.0%.
    if missing > 0 { rate.min(999) } else { rate }
}

fn json_string(value: &str) -> String {
    let mut json = String::from('"');
    for c in value.chars() {
        match c {
            '"' | '\\' => json.extend(['\\', c]),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            '\0'..' ' => json.push_str(&format!("\\u{:04x}", c as u32)),
            _ => json.push(c),
        }
    }
    json.push('"');
    json
}
