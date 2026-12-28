use std::path::{Path, PathBuf};
use std::{cmp, fs, io};

use log::{info, warn};

/// スキンに関係なく使う代替フォントのフォルダー
pub const DIRECTORY: &str = "font";
/// 代替フォントが可変フォントのときに使う太さ
pub const WEIGHT: f32 = 500.0;
/// 言語が分からない漢字は日本語とみなす。BMS の文字列は慣習的に日本語なので
const HAN_LANGUAGE: &str = "ja";

/// 収録範囲から見分ける文字体系
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Script {
    Kana,
    Hangul,
    Han,
    Thai,
    Cyrillic,
}

impl Script {
    pub const ALL: [Self; 5] = [
        Self::Kana,
        Self::Hangul,
        Self::Han,
        Self::Thai,
        Self::Cyrillic,
    ];

    pub fn characters(self) -> impl Iterator<Item = char> {
        let ranges: &[(char, char)] = match self {
            Self::Kana => &[('ぁ', 'ゖ'), ('ァ', 'ヺ')],
            Self::Hangul => &[('가', '힣')],
            Self::Han => &[('一', '\u{9fff}')],
            Self::Thai => &[('ก', 'ฺ'), ('฿', '๛')],
            Self::Cyrillic => &[('\u{400}', '\u{52f}')],
        };
        ranges.iter().flat_map(|(first, last)| *first..=*last)
    }

    /// ISO 15924 の文字体系を、収録範囲だけで判断するときの根拠。ラテン文字はどのフォントにもあるので使わない
    fn evidence(script: &str) -> Option<Self> {
        Some(match script {
            "Jpan" | "Hira" | "Kana" => Self::Kana,
            "Kore" | "Hang" => Self::Hangul,
            "Hans" | "Hant" | "Hani" => Self::Han,
            "Thai" => Self::Thai,
            "Cyrl" => Self::Cyrillic,
            _ => return None,
        })
    }
}

/// フォントが対象にしている言語
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Languages {
    /// meta 表の、デザインの対象にした言語
    pub design: Vec<String>,
    /// meta 表の、対応している言語
    pub supported: Vec<String>,
    /// 半分以上を収録している文字体系
    pub scripts: Vec<Script>,
    /// 基本ラテン文字を収録しているか
    pub has_latin: bool,
}

/// 言語、文字体系、地域。分からないものは空
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LanguageTag {
    pub language: String,
    pub script: String,
    pub region: String,
}

fn likely_script(language: &str, region: &str) -> &'static str {
    match (language, region) {
        ("zh", "TW" | "HK" | "MO") => "Hant",
        ("zh", _) => "Hans",
        ("ja", _) => "Jpan",
        ("ko", _) => "Kore",
        ("th", _) => "Thai",
        ("en" | "de" | "es" | "fr" | "it" | "pt" | "vi", _) => "Latn",
        ("ru" | "uk", _) => "Cyrl",
        _ => "",
    }
}

/// 一つの言語だけが使う文字体系なら、その言語
fn language_of(script: &str) -> &'static str {
    match script {
        "Hani" => HAN_LANGUAGE,
        "Jpan" | "Hira" | "Kana" => "ja",
        "Kore" | "Hang" => "ko",
        "Hans" | "Hant" => "zh",
        "Thai" => "th",
        _ => "",
    }
}

/// 合わせて使う文字体系なら、その構成
fn script_parts(script: &str) -> &'static [&'static str] {
    match script {
        "Jpan" => &["Hani", "Hira", "Kana"],
        "Kore" => &["Hang", "Hani"],
        "Hans" | "Hant" => &["Hani"],
        _ => &[],
    }
}

impl LanguageTag {
    /// BCP 47 か、言語を省いた OpenType の言語タグを読み、省かれたものを補う。不正なら `None`
    pub fn parse(tag: &str) -> Option<Self> {
        let is_alphabetic = |part: &str| part.chars().all(|c| c.is_ascii_alphabetic());
        let mut parsed = Self::default();
        let tag = tag.trim().split('.').next()?.replace('_', "-");
        let mut parts = tag.split('-').peekable();
        let first = parts.peek()?;
        if (2..=8).contains(&first.len()) && first.len() != 4 && is_alphabetic(first) {
            parsed.language = parts.next()?.to_ascii_lowercase();
        } else if first.len() != 4 || !is_alphabetic(first) {
            return None;
        }
        if parsed.language == "und" {
            parsed.language.clear();
        }
        if let Some(script) = parts.next_if(|part| part.len() == 4 && is_alphabetic(part)) {
            let (head, tail) = script.split_at(1);
            parsed.script = head.to_ascii_uppercase() + &tail.to_ascii_lowercase();
        }
        let region = parts.next_if(|part| part.len() == 2 && is_alphabetic(part));
        parsed.region = region.unwrap_or_default().to_ascii_uppercase();
        if parsed.language.is_empty() && parsed.script.is_empty() {
            return None;
        }
        if parsed.language.is_empty() {
            parsed.language = language_of(&parsed.script).to_owned();
        }
        if parsed.script.is_empty() {
            parsed.script = likely_script(&parsed.language, &parsed.region).to_owned();
        }
        Some(parsed)
    }

    /// 使っている言語
    pub fn of_user() -> Option<Self> {
        Self::parse(&sys_locale::get_locale()?)
    }

    /// 使う言語 `wanted` との一致度。0 なら合わない
    fn match_score(&self, wanted: &Self) -> u32 {
        let is_unknown = |value: &str| value.is_empty();
        let agrees = |one: &str, other: &str| is_unknown(one) || is_unknown(other) || one == other;
        let scripts_agree = agrees(&self.script, &wanted.script)
            || script_parts(&self.script).contains(&&*wanted.script)
            || script_parts(&wanted.script).contains(&&*self.script);
        if is_unknown(&wanted.language)
            || !agrees(&self.language, &wanted.language)
            || !scripts_agree
            || !agrees(&self.region, &wanted.region)
        {
            return 0;
        }
        let same = |one: &str, other: &str| u32::from(!is_unknown(one) && one == other);
        1 + same(&self.language, &wanted.language)
            + same(&self.script, &wanted.script)
            + same(&self.region, &wanted.region)
    }
}

impl Languages {
    /// 使う言語との適合度。0 なら合わない
    pub fn match_score(&self, wanted: &LanguageTag) -> u32 {
        let best = |tags: &[String]| {
            let tags = tags.iter().filter_map(|tag| LanguageTag::parse(tag));
            tags.map(|tag| tag.match_score(wanted)).max().unwrap_or(0)
        };
        let (design, supported) = (best(&self.design), best(&self.supported));
        if design > 0 {
            return design * 100;
        }
        if supported > 0 {
            return supported * 10;
        }
        if !self.design.is_empty() || !self.supported.is_empty() {
            return 0;
        }
        let evidence = Script::evidence(&wanted.script);
        u32::from(evidence.is_some_and(|script| self.scripts.contains(&script)))
    }
}

/// 代替フォントを、使う言語に合うもの、見つけた順、記号だけのフォントの順に並べる。
/// 文字ごとに、その文字を持つ最初のフォントを使う
pub fn prefer_language<T>(
    fonts: &mut [T],
    languages: impl Fn(&T) -> &Languages,
    wanted: Option<&LanguageTag>,
) {
    let is_latin = wanted.is_some_and(|wanted| wanted.script == "Latn");
    fonts.sort_by_key(|font| {
        let languages = languages(font);
        let score = wanted.map_or(0, |wanted| languages.match_score(wanted));
        let is_symbols = !languages.has_latin && (score == 0 || is_latin);
        (is_symbols, cmp::Reverse(if is_symbols { 0 } else { score }))
    });
}

/// フォルダーの中のフォント。パスの順
pub fn collect(directory: &Path) -> Vec<PathBuf> {
    let list = || -> io::Result<Vec<PathBuf>> {
        let mut fonts = Vec::new();
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            if path.is_file() && is_scalable(&path) {
                fonts.push(path);
            }
        }
        fonts.sort();
        Ok(fonts)
    };
    if !directory.is_dir() {
        return Vec::new();
    }
    let directory = directory.display();
    let fonts = list().unwrap_or_else(|error| {
        warn!("Global fallback font folder read failed: {directory} - {error}");
        Vec::new()
    });
    if fonts.is_empty() {
        info!("Global fallback font folder has no .ttf/.otf/.ttc files: {directory}");
    }
    fonts
}

/// 拡大縮小できるフォントか
pub fn is_scalable(path: &Path) -> bool {
    let extension = path.extension().and_then(|extension| extension.to_str());
    extension.is_some_and(|extension| {
        ["ttf", "otf", "ttc"]
            .iter()
            .any(|known| extension.eq_ignore_ascii_case(known))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(font: &str, wanted: &str) -> u32 {
        let tags = [font, wanted].map(|tag| LanguageTag::parse(tag).unwrap());
        tags[0].match_score(&tags[1])
    }

    #[test]
    fn matches_languages_by_script_and_region() {
        assert!(score("ko-KR", "ko-Kore") > 0);
        assert!(score("Hira", "ja-JP") > 0);
        assert!(score("zh-Hant", "zh-TW") > score("Hani", "zh-TW"));
        assert_eq!(score("zh-Hans", "zh-TW"), 0);
        assert_eq!(score("Latn", "ko-KR"), 0);
        assert_eq!(LanguageTag::parse("C"), None);
    }

    #[test]
    fn puts_symbol_fonts_last() {
        let font = |scripts: &[Script], has_latin| Languages {
            scripts: scripts.to_vec(),
            has_latin,
            ..Languages::default()
        };
        let mut fonts = [
            ("symbols", font(&[], false)),
            ("latin", font(&[], true)),
            ("korean", font(&[Script::Hangul], false)),
        ];
        let korean = LanguageTag::parse("ko_KR.UTF-8");
        prefer_language(&mut fonts, |font| &font.1, korean.as_ref());
        assert_eq!(
            fonts.each_ref().map(|font| font.0),
            ["korean", "latin", "symbols"]
        );
    }
}
