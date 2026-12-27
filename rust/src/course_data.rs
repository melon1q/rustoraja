use serde::{Deserialize, Serialize};

use crate::bms::model::BmsModel;
use crate::gdx_json::serde_by_name;
use crate::play::GaugeProperty;
use crate::song::SongData;
use crate::{Validatable, remove_invalid_elements};

/// コースデータ
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CourseData {
    /// コース名
    pub name: String,
    /// 楽曲
    #[serde(rename = "hash")]
    pub songs: Vec<Option<SongData>>,
    /// コースの制限
    pub constraint: Vec<CourseDataConstraint>,
    /// トロフィー条件
    pub trophy: Vec<Option<TrophyData>>,
    /// 公開するかどうか
    pub release: bool,
}

impl Default for CourseData {
    fn default() -> Self {
        Self {
            name: String::new(),
            songs: Vec::new(),
            constraint: Vec::new(),
            trophy: Vec::new(),
            release: true,
        }
    }
}

impl CourseData {
    pub fn set_models(&mut self, models: Vec<BmsModel>) {
        let songs = models
            .into_iter()
            .map(|model| Some(SongData::from_model(model, false)));
        self.songs = songs.collect();
    }

    pub fn is_class_course(&self) -> bool {
        self.constraint
            .iter()
            .any(|constraint| constraint.kind() == 0)
    }

    pub fn shrink(&mut self) {
        self.songs.iter_mut().flatten().for_each(SongData::shrink);
    }
}

impl Validatable for CourseData {
    fn validate(&mut self) -> bool {
        if self.songs.is_empty() {
            return false;
        }
        if self.name.is_empty() {
            self.name = "No Course Title".into();
        }
        for (i, song) in self.songs.iter_mut().enumerate() {
            let Some(song) = song else { return false };
            if song.title.is_empty() {
                song.title = format!("course {}", i + 1);
            }
            if !song.validate() {
                return false;
            }
        }
        // 種類ごとに最初の制約だけを残す
        let constraints = std::mem::take(&mut self.constraint);
        let first = |kind| constraints.iter().copied().find(|c| c.kind() == kind);
        self.constraint = (0..5).filter_map(first).collect();
        let trophy = remove_invalid_elements(std::mem::take(&mut self.trophy));
        self.trophy = trophy.into_iter().map(Some).collect();
        true
    }
}

/// コースの制約
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CourseDataConstraint {
    /// 段位
    Class,
    /// 段位(ミラーOK)
    Mirror,
    /// 段位(ランダムOK)
    Random,
    /// ハイスピード機能禁止
    NoSpeed,
    /// GOOD判定なし
    NoGood,
    /// GREAT判定なし
    NoGreat,
    /// LR2ゲージ
    GaugeLr2,
    /// 5KEYゲージ
    Gauge5Keys,
    /// 7KEYゲージ
    Gauge7Keys,
    /// PMSゲージ
    Gauge9Keys,
    /// 24KEYゲージ
    Gauge24Keys,
    /// LNモード
    Ln,
    /// CNモード
    Cn,
    /// HCNモード
    Hcn,
}

serde_by_name!(CourseDataConstraint);

impl CourseDataConstraint {
    pub const ALL: [Self; 14] = [
        Self::Class,
        Self::Mirror,
        Self::Random,
        Self::NoSpeed,
        Self::NoGood,
        Self::NoGreat,
        Self::GaugeLr2,
        Self::Gauge5Keys,
        Self::Gauge7Keys,
        Self::Gauge9Keys,
        Self::Gauge24Keys,
        Self::Ln,
        Self::Cn,
        Self::Hcn,
    ];

    const fn spec(self) -> (&'static str, &'static str, usize) {
        match self {
            Self::Class => ("CLASS", "grade", 0),
            Self::Mirror => ("MIRROR", "grade_mirror", 0),
            Self::Random => ("RANDOM", "grade_random", 0),
            Self::NoSpeed => ("NO_SPEED", "no_speed", 1),
            Self::NoGood => ("NO_GOOD", "no_good", 2),
            Self::NoGreat => ("NO_GREAT", "no_great", 2),
            Self::GaugeLr2 => ("GAUGE_LR2", "gauge_lr2", 3),
            Self::Gauge5Keys => ("GAUGE_5KEYS", "gauge_5k", 3),
            Self::Gauge7Keys => ("GAUGE_7KEYS", "gauge_7k", 3),
            Self::Gauge9Keys => ("GAUGE_9KEYS", "gauge_9k", 3),
            Self::Gauge24Keys => ("GAUGE_24KEYS", "gauge_24k", 3),
            Self::Ln => ("LN", "ln", 4),
            Self::Cn => ("CN", "cn", 4),
            Self::Hcn => ("HCN", "hcn", 4),
        }
    }

    /// Java の enum 定数名。コースのファイルに使う
    pub const fn name(self) -> &'static str {
        self.spec().0
    }

    /// 難易度表での名前
    pub const fn table_name(self) -> &'static str {
        self.spec().1
    }

    /// 種類。同じ種類の制約は1つだけ使う
    pub const fn kind(self) -> usize {
        self.spec().2
    }

    pub fn from_table_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|constraint| constraint.table_name() == name)
    }

    /// ゲージの制約なら、その仕様
    pub const fn gauge(self) -> Option<GaugeProperty> {
        match self {
            Self::GaugeLr2 => Some(GaugeProperty::Lr2),
            Self::Gauge5Keys => Some(GaugeProperty::FiveKeys),
            Self::Gauge7Keys => Some(GaugeProperty::SevenKeys),
            Self::Gauge9Keys => Some(GaugeProperty::Pms),
            Self::Gauge24Keys => Some(GaugeProperty::Keyboard),
            _ => None,
        }
    }
}

/// コースデータのトロフィー条件
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TrophyData {
    pub name: Option<String>,
    pub missrate: f32,
    pub scorerate: f32,
}

impl Validatable for TrophyData {
    fn validate(&mut self) -> bool {
        self.name.is_some() && self.missrate > 0.0 && self.scorerate < 100.0
    }
}
