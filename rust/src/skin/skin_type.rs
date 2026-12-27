use crate::bms::model::Mode;

/// スキンタイプ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkinType {
    Play7Keys,
    Play5Keys,
    Play14Keys,
    Play10Keys,
    Play9Keys,
    MusicSelect,
    Decide,
    Result,
    KeyConfig,
    SkinSelect,
    SoundSet,
    Theme,
    Play7KeysBattle,
    Play5KeysBattle,
    Play9KeysBattle,
    CourseResult,
    Play24Keys,
    Play24KeysDouble,
    Play24KeysBattle,
}

impl SkinType {
    /// ID 順
    pub const ALL: [Self; 19] = [
        Self::Play7Keys,
        Self::Play5Keys,
        Self::Play14Keys,
        Self::Play10Keys,
        Self::Play9Keys,
        Self::MusicSelect,
        Self::Decide,
        Self::Result,
        Self::KeyConfig,
        Self::SkinSelect,
        Self::SoundSet,
        Self::Theme,
        Self::Play7KeysBattle,
        Self::Play5KeysBattle,
        Self::Play9KeysBattle,
        Self::CourseResult,
        Self::Play24Keys,
        Self::Play24KeysDouble,
        Self::Play24KeysBattle,
    ];

    /// 名称、プレイモード、BATTLE のレーン配置のモード
    const fn spec(self) -> (&'static str, Option<Mode>, Option<Mode>) {
        match self {
            Self::Play7Keys => ("7KEYS", Some(Mode::Beat7K), None),
            Self::Play5Keys => ("5KEYS", Some(Mode::Beat5K), None),
            Self::Play14Keys => ("14KEYS", Some(Mode::Beat14K), None),
            Self::Play10Keys => ("10KEYS", Some(Mode::Beat10K), None),
            Self::Play9Keys => ("9KEYS", Some(Mode::Popn9K), None),
            Self::MusicSelect => ("MUSIC SELECT", None, None),
            Self::Decide => ("DECIDE", None, None),
            Self::Result => ("RESULT", None, None),
            Self::KeyConfig => ("KEY CONFIG", None, None),
            Self::SkinSelect => ("SKIN SELECT", None, None),
            Self::SoundSet => ("SOUND SET", None, None),
            Self::Theme => ("THEME", None, None),
            Self::Play7KeysBattle => ("7KEYS BATTLE", Some(Mode::Beat7K), Some(Mode::Beat14K)),
            Self::Play5KeysBattle => ("5KEYS BATTLE", Some(Mode::Beat5K), Some(Mode::Beat10K)),
            // 9KEYS を左右に並べたモードはないので、レーンは 9KEYS のまま(プレイでは使わない)
            Self::Play9KeysBattle => ("9KEYS BATTLE", Some(Mode::Popn9K), Some(Mode::Popn9K)),
            Self::CourseResult => ("COURSE RESULT", None, None),
            Self::Play24Keys => ("24KEYS", Some(Mode::Keyboard24K), None),
            Self::Play24KeysDouble => ("24KEYS DOUBLE", Some(Mode::Keyboard24KDouble), None),
            Self::Play24KeysBattle => (
                "24KEYS BATTLE",
                Some(Mode::Keyboard24K),
                Some(Mode::Keyboard24KDouble),
            ),
        }
    }

    pub const fn id(self) -> i32 {
        self as i32
    }

    pub fn from_id(id: i32) -> Option<Self> {
        usize::try_from(id)
            .ok()
            .and_then(|id| Self::ALL.get(id))
            .copied()
    }

    pub const fn name(self) -> &'static str {
        self.spec().0
    }

    /// プレイ可能なスキンかどうか
    pub const fn is_play(self) -> bool {
        self.mode().is_some()
    }

    /// プレイモード(譜面のキーモード)。BATTLE では変換前の SP のモード
    pub const fn mode(self) -> Option<Mode> {
        self.spec().1
    }

    /// スキンのレーン配置のモード。BATTLE では 1P/2P を左右に並べたモード、それ以外は `mode` と同じ
    pub const fn lane_mode(self) -> Option<Mode> {
        match self.spec() {
            (_, mode, None) => mode,
            (_, _, lane_mode) => lane_mode,
        }
    }

    pub const fn is_battle(self) -> bool {
        self.spec().2.is_some()
    }

    /// プレイ中の譜面(変換後)のモードに合うプレイスキンの種類を返す
    pub fn play_skin_type(lane_mode: Mode, battle: bool) -> Option<Self> {
        Self::ALL.into_iter().find(|skin| {
            skin.is_battle() == battle
                && skin.lane_mode() == Some(lane_mode)
                && (!battle || skin.mode() != skin.lane_mode())
        })
    }

    /// BATTLE スキンが無い場合に代わりに使うスキンの種類(同じレーン配置の通常のプレイスキン)。
    /// BATTLE 以外は `None`
    pub fn battle_fallback(self) -> Option<Self> {
        if !self.is_battle() {
            return None;
        }
        Self::play_skin_type(self.lane_mode()?, false)
    }
}
