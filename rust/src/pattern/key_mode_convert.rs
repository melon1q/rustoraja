use super::AssistLevel;
use crate::bms::model::Mode;
use crate::{PlayerConfig, ReplayData};

/// KEY MODE CONVERT: 譜面のキーモードを別のモードに変換してプレイする機能の種類。
///
/// 変換は `ModeModifier` が行う。各変換は変換元/変換先のモード、譜面オプション(RANDOM)を
/// 変換の前後どちらで掛けるか、アシストレベルを持つ。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyModeConvert {
    /// 変換しない
    #[default]
    Off,
    /// 7KEYS を 9KEYS(PMS) に並べ直す。RANDOM は 7KEYS で掛けてから変換する
    SevenToNine,
    /// SP 譜面を左右に複製して DP にする。RANDOM は変換後の DP として 1P/2P 別に掛ける
    DoubleMirror,
    /// SP 譜面を左右に複製し、1P と 2P で対戦する(BATTLE スキンでプレイする)。
    /// 譜面の作り方は DOUBLE MIRROR と同じで、RANDOM は変換後に 1P/2P 別に掛ける
    Battle,
}

/// 譜面オプション(RANDOM)を掛ける位置
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RandomStage {
    /// 変換元のモードで RANDOM を掛けてから変換する
    BeforeConvert,
    /// 変換してから変換先のモードで RANDOM を掛ける
    AfterConvert,
}

impl KeyModeConvert {
    /// ID 順
    pub const ALL: [Self; 4] = [
        Self::Off,
        Self::SevenToNine,
        Self::DoubleMirror,
        Self::Battle,
    ];

    pub const fn random_stage(self) -> RandomStage {
        match self {
            Self::Off | Self::SevenToNine => RandomStage::BeforeConvert,
            Self::DoubleMirror | Self::Battle => RandomStage::AfterConvert,
        }
    }

    pub const fn id(self) -> i32 {
        self as i32
    }

    /// 指定 ID の変換を返す。範囲外は OFF
    pub fn of(id: i32) -> Self {
        let convert = usize::try_from(id).ok().and_then(|id| Self::ALL.get(id));
        convert.copied().unwrap_or_default()
    }

    /// 変換先のモードを返す。この変換を掛けられないモードなら `None`
    pub const fn target(self, source: Mode) -> Option<Mode> {
        match (self, source) {
            (Self::SevenToNine, Mode::Beat7K) => Some(Mode::Popn9K),
            (Self::DoubleMirror | Self::Battle, Mode::Beat5K) => Some(Mode::Beat10K),
            (Self::DoubleMirror | Self::Battle, Mode::Beat7K) => Some(Mode::Beat14K),
            (Self::DoubleMirror | Self::Battle, Mode::Keyboard24K) => Some(Mode::Keyboard24KDouble),
            _ => None,
        }
    }
}

/// 変換の設定一式。変換の種類と、変換ごとの追加設定を持つ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ConvertSetting {
    pub convert: KeyModeConvert,
    seven_to_nine_pattern: i32,
    seven_to_nine_type: i32,
    double_mirror_scratch: i32,
}

impl Default for ConvertSetting {
    fn default() -> Self {
        Self::new(
            KeyModeConvert::Off,
            Self::DEFAULT_SEVEN_TO_NINE_PATTERN,
            0,
            0,
        )
    }
}

impl ConvertSetting {
    /// 7to9 の皿位置の既定値 (SC2KEY3~9)
    pub const DEFAULT_SEVEN_TO_NINE_PATTERN: i32 = 3;

    /// 範囲外の値は直す
    ///
    /// - `seven_to_nine_pattern`: 7to9 の皿位置
    ///   1:SC1KEY2~8 2:SC1KEY3~9 3:SC2KEY3~9 4:SC8KEY1~7 5:SC9KEY1~7 6:SC9KEY2~8
    /// - `seven_to_nine_type`: 7to9 の皿の処理 0:そのまま 1:連打回避 2:交互
    /// - `double_mirror_scratch`: DOUBLE MIRROR / BATTLE の皿 0:手動 1:AUTO
    pub fn new(
        convert: KeyModeConvert,
        seven_to_nine_pattern: i32,
        seven_to_nine_type: i32,
        double_mirror_scratch: i32,
    ) -> Self {
        let known_pattern = (1..=6).contains(&seven_to_nine_pattern);
        Self {
            convert,
            seven_to_nine_pattern: if known_pattern {
                seven_to_nine_pattern
            } else {
                Self::DEFAULT_SEVEN_TO_NINE_PATTERN
            },
            seven_to_nine_type: seven_to_nine_type.clamp(0, 2),
            double_mirror_scratch: double_mirror_scratch.clamp(0, 1),
        }
    }

    pub fn seven_to_nine_pattern(&self) -> i32 {
        self.seven_to_nine_pattern
    }

    pub fn seven_to_nine_type(&self) -> i32 {
        self.seven_to_nine_type
    }

    pub fn double_mirror_scratch(&self) -> i32 {
        self.double_mirror_scratch
    }

    /// プレイヤー設定から変換設定を作る
    pub fn from_config(config: &PlayerConfig) -> Self {
        Self::new(
            config.key_mode_convert(),
            config.seven_to_nine_pattern(),
            config.seven_to_nine_type,
            config.double_mirror_scratch(),
        )
    }

    /// リプレイ(または譜面再現用のオプション)から変換設定を読む。
    ///
    /// 変換が記録されていない旧形式は次の規則で読み替える。
    /// doubleoption 2/3 (旧 BATTLE / BATTLE AS) は DOUBLE MIRROR (手動/AUTO)、
    /// sevenToNinePattern が 1 以上なら 7to9。
    /// どちらでもなければ `unspecified` を返す。
    /// 皿の処理を記録していない旧形式では `unspecified` の皿の処理を使う。
    pub fn from_replay(replay: &ReplayData, unspecified: Self) -> Self {
        let scratch_type = replay
            .seven_to_nine_type
            .unwrap_or(unspecified.seven_to_nine_type);
        let setting = |convert, scratch| {
            Self::new(convert, replay.seven_to_nine_pattern, scratch_type, scratch)
        };
        if replay.key_mode_convert >= 0 {
            setting(
                KeyModeConvert::of(replay.key_mode_convert),
                replay.double_mirror_scratch,
            )
        } else if replay.doubleoption >= 2 {
            setting(
                KeyModeConvert::DoubleMirror,
                i32::from(replay.doubleoption == 3),
            )
        } else if replay.seven_to_nine_pattern > 0 {
            setting(KeyModeConvert::SevenToNine, 0)
        } else {
            unspecified
        }
    }

    /// 変換設定をリプレイに書き込む。旧形式の doubleoption 2/3 は 0 に戻す
    pub fn write_to(&self, replay: &mut ReplayData) {
        replay.key_mode_convert = self.convert.id();
        replay.seven_to_nine_pattern = self.legacy_seven_to_nine_pattern();
        replay.seven_to_nine_type = Some(self.seven_to_nine_type);
        replay.double_mirror_scratch = self.double_mirror_scratch;
        replay.doubleoption = normalize_double_option(replay.doubleoption);
    }

    /// 指定モードの譜面に実際に掛かる設定を返す。掛けられない変換は OFF にする
    pub fn effective(self, source: Mode) -> Self {
        match self.convert.target(source) {
            Some(_) => self,
            None => self.without_convert(),
        }
    }

    /// 変換を OFF にした設定。皿位置などの値は残す
    pub fn without_convert(self) -> Self {
        Self {
            convert: KeyModeConvert::Off,
            ..self
        }
    }

    pub fn target(&self, source: Mode) -> Option<Mode> {
        self.convert.target(source)
    }

    /// この変換のアシストレベル
    pub fn assist(&self) -> AssistLevel {
        match self.convert {
            KeyModeConvert::Off => AssistLevel::None,
            KeyModeConvert::SevenToNine => AssistLevel::LightAssist,
            // BATTLE は 1P/2P のスコアを分けるまでは DOUBLE MIRROR と同じ扱いにして、通常のスコアとして残さない
            _ if self.double_mirror_scratch == 1 => AssistLevel::Assist,
            KeyModeConvert::DoubleMirror | KeyModeConvert::Battle => AssistLevel::LightAssist,
        }
    }

    /// 旧 DP オプション(スキン ID 54)の値。DOUBLE MIRROR なら 2(手動)/3(AUTO)、それ以外は doubleoption
    pub fn legacy_double_option(&self, doubleoption: i32) -> i32 {
        match self.convert {
            KeyModeConvert::DoubleMirror => 2 + self.double_mirror_scratch,
            _ => normalize_double_option(doubleoption),
        }
    }

    /// 旧 7to9 皿位置(スキン ID 360)の値。7to9 なら皿位置、それ以外は 0(OFF)
    pub fn legacy_seven_to_nine_pattern(&self) -> i32 {
        match self.convert {
            KeyModeConvert::SevenToNine => self.seven_to_nine_pattern,
            _ => 0,
        }
    }
}

/// BATTLE でプレイした(またはする)リプレイ・プレイ情報か
pub fn is_battle(replay: &ReplayData) -> bool {
    KeyModeConvert::of(replay.key_mode_convert) == KeyModeConvert::Battle
}

/// DP オプションを 0(OFF)/1(FLIP) に正規化する。旧 BATTLE の 2/3 は 0
pub fn normalize_double_option(doubleoption: i32) -> i32 {
    i32::from(doubleoption == 1)
}
