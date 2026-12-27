use crate::gdx_json::serde_by_name;
use crate::song::{SongData, SongInformation};

/// 選曲時の譜面類似度フィルター。
///
/// ノーツ数プロファイルは最も距離が小さいものに譜面を分類する。条件型フィルターは
/// 指定された譜面要素の閾値で抽出する。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DifficultyFilter {
    #[default]
    All,
    Beginner,
    Normal,
    Hyper,
    Another,
    Insane,
    ScratchChart,
    LongNoteChart,
    SpeedChangeChart,
}

serde_by_name!(DifficultyFilter);

const NOTES_SCALE: f64 = 250.0;

impl DifficultyFilter {
    pub const ALL: [Self; 9] = [
        Self::All,
        Self::Beginner,
        Self::Normal,
        Self::Hyper,
        Self::Another,
        Self::Insane,
        Self::ScratchChart,
        Self::LongNoteChart,
        Self::SpeedChangeChart,
    ];

    /// Java の enum 定数名
    pub const fn name(self) -> &'static str {
        match self {
            Self::All => "ALL",
            Self::Beginner => "BEGINNER",
            Self::Normal => "NORMAL",
            Self::Hyper => "HYPER",
            Self::Another => "ANOTHER",
            Self::Insane => "INSANE",
            Self::ScratchChart => "SCRATCH_CHART",
            Self::LongNoteChart => "LONG_NOTE_CHART",
            Self::SpeedChangeChart => "SPEED_CHANGE_CHART",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ScratchChart => "SCRATCH CHART",
            Self::LongNoteChart => "LONG NOTE CHART",
            Self::SpeedChangeChart => "SPEED CHANGE CHART",
            _ => self.name(),
        }
    }

    /// スキンが使う番号
    pub const fn skin_number(self) -> i32 {
        self as i32
    }

    pub const fn requires_song_information(self) -> bool {
        matches!(self, Self::ScratchChart | Self::LongNoteChart)
    }

    /// ノーツ数プロファイルの中心
    const fn target_notes(self) -> Option<f64> {
        match self {
            Self::Beginner => Some(0.0),
            Self::Normal => Some(500.0),
            Self::Hyper => Some(700.0),
            Self::Another => Some(1300.0),
            Self::Insane => Some(2700.0),
            _ => None,
        }
    }

    /// 指定された譜面が、このフィルターに一致するかを返す。
    pub fn matches(self, song: &SongData) -> bool {
        let is_common = |count: fn(&SongInformation) -> i32, scale| {
            song.information().is_some_and(|info| {
                let total = info.n + info.ln + info.s + info.ls;
                total > 0 && count(info) * scale >= total
            })
        };
        match self {
            Self::All => true,
            Self::ScratchChart => is_common(|info| info.s + info.ls, 8),
            Self::LongNoteChart => is_common(|info| info.ln + info.ls, 20),
            Self::SpeedChangeChart => {
                song.minbpm != song.maxbpm || song.has_scroll_change() || song.has_stop_sequence()
            }
            _ => Self::closest(song) == self,
        }
    }

    pub fn similarity_distance(self, song: &SongData) -> f64 {
        self.target_notes().map_or(0.0, |target| {
            (f64::from(song.notes) - target).abs() / NOTES_SCALE
        })
    }

    fn closest(song: &SongData) -> Self {
        let mut closest = Self::Beginner;
        for filter in [Self::Normal, Self::Hyper, Self::Another, Self::Insane] {
            // 各プロファイルの境界値では、従来の閾値判定と同様に上位側を選ぶ。
            if filter.similarity_distance(song) <= closest.similarity_distance(song) {
                closest = filter;
            }
        }
        closest
    }
}
