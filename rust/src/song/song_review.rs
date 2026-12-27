/// ユーザーの楽曲評価情報
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SongReview {
    /// 譜面のハッシュ値
    pub sha256: Option<String>,
    pub tag: Option<String>,
    pub comment: Option<String>,
    favorite: i32,
    hidden: i32,
    #[serde(rename = "levelreview")]
    level_review: f64,
    #[serde(rename = "levelreviewText")]
    level_review_text: String,
}

impl Default for SongReview {
    fn default() -> Self {
        Self {
            sha256: None,
            tag: Some(String::new()),
            comment: Some(String::new()),
            favorite: 0,
            hidden: 0,
            level_review: 0.0,
            level_review_text: String::new(),
        }
    }
}

impl SongReview {
    pub const FAVORITE_SONG: i32 = 1;
    pub const FAVORITE_CHART: i32 = 2;
    pub const INVISIBLE_SONG: i32 = 4;
    pub const INVISIBLE_CHART: i32 = 8;

    /// Local visibility only: bit 1 hides the song, bit 2 hides the chart.
    pub fn hidden(&self) -> i32 {
        self.hidden
    }

    pub fn set_hidden(&mut self, hidden: i32) {
        self.hidden = hidden & 3;
    }

    /// Legacy skins still consume bookmarks/visibility as a single four-bit value.
    pub fn favorite(&self) -> i32 {
        self.favorite | (self.hidden << 2)
    }

    pub fn set_favorite(&mut self, favorite: i32) {
        self.favorite = favorite & 3;
        self.hidden = (favorite >> 2) & 3;
    }

    pub fn level_review(&self) -> f64 {
        self.level_review
    }

    pub fn set_level_review(&mut self, level_review: f64) {
        self.level_review = level_review;
        self.level_review_text = if level_review.is_finite() && level_review > 0.0 {
            // `{}` is the shortest round-trip decimal without exponent or trailing zeros, i.e.
            // BigDecimal.valueOf(x).stripTrailingZeros().toPlainString().
            level_review.to_string()
        } else {
            String::new()
        };
    }

    /// 表示用のレベル。未評価は空文字列
    pub fn level_review_text(&self) -> &str {
        &self.level_review_text
    }
}
