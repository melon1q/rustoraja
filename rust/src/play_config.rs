use serde::{Deserialize, Serialize};

use crate::play::JudgeAlgorithm;

/// プレイコンフィグ。モード毎に保持するべき値についてはこちらに格納する
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PlayConfig {
    /// ハイスピード。1.0で等速
    pub hispeed: f32,
    /// デュレーション(ノーツ表示時間)
    pub duration: i32,
    /// CONSTANT 使用
    pub enable_constant: bool,
    /// CONSTANT フェードイン時間(ms)
    pub constant_fadein_time: i32,
    /// ハイスピード固定。固定する場合はデュレーションが有効となり、固定しない場合はハイスピードが有効になる
    pub fixhispeed: i32,
    /// ハイスピード変化間隔
    pub hispeedmargin: f32,
    /// レーンカバー表示量(0-1)
    pub lanecover: f32,
    /// レーンカバー使用
    pub enablelanecover: bool,
    /// リフト表示量(0-1)
    pub lift: f32,
    /// リフト使用
    pub enablelift: bool,
    /// HIDDEN表示量(0-1)
    pub hidden: f32,
    /// HIDDEN使用
    pub enablehidden: bool,
    /// LR2 buttons 50/51: 0 OFF, 1 HIDDEN, 2 SUDDEN, 3 HIDDEN+SUDDEN.
    pub note_visibility: i32,
    /// レーンカバー変化間隔(低速)
    pub lanecovermarginlow: f32,
    /// レーンカバー変化間隔(高速)
    pub lanecovermarginhigh: f32,
    /// レーンカバー変化速度切り替え時間
    pub lanecoverswitchduration: i32,
    /// HI-SPEED固定自動調整：レーンカバーを変化するとHI-SPEED固定を現在のBPMに自動的に調整する（皿チョン）
    pub hispeedautoadjust: bool,
    /// Fine HI-SPEED adjustment with START + analog scratch when covers and auto adjust are disabled.
    pub analog_scratch_hispeed: bool,
    /// 判定アルゴリズム
    pub judgetype: String,
}

impl Default for PlayConfig {
    fn default() -> Self {
        Self {
            hispeed: 1.0,
            duration: 500,
            enable_constant: false,
            constant_fadein_time: 100,
            fixhispeed: Self::FIX_HISPEED_MAINBPM,
            hispeedmargin: 0.25,
            lanecover: 0.2,
            enablelanecover: true,
            lift: 0.1,
            enablelift: false,
            hidden: 0.1,
            enablehidden: false,
            note_visibility: 0,
            lanecovermarginlow: 0.001,
            lanecovermarginhigh: 0.01,
            lanecoverswitchduration: 500,
            hispeedautoadjust: false,
            analog_scratch_hispeed: false,
            judgetype: JudgeAlgorithm::Combo.name().into(),
        }
    }
}

impl PlayConfig {
    pub const HISPEED_MAX: f32 = 20.0;
    pub const HISPEED_MIN: f32 = 0.01;
    pub const DURATION_MAX: i32 = 10_000;
    pub const DURATION_MIN: i32 = 1;
    pub const CONSTANT_FADEIN_MAX: i32 = 1000;
    pub const CONSTANT_FADEIN_MIN: i32 = -1000;
    pub const FIX_HISPEED_OFF: i32 = 0;
    pub const FIX_HISPEED_STARTBPM: i32 = 1;
    pub const FIX_HISPEED_MAXBPM: i32 = 2;
    pub const FIX_HISPEED_MAINBPM: i32 = 3;
    pub const FIX_HISPEED_MINBPM: i32 = 4;
    pub const HISPEEDMARGIN_MAX: f32 = 10.0;
    pub const HISPEEDMARGIN_MIN: f32 = 0.0;

    /// 知らない名前なら COMBO
    pub fn judge_algorithm(&self) -> JudgeAlgorithm {
        JudgeAlgorithm::from_name(&self.judgetype).unwrap_or_default()
    }

    pub fn validate(&mut self) {
        let clamp = |value: &mut f32, min, max, default| {
            *value = if value.is_finite() {
                value.clamp(min, max)
            } else {
                default
            };
        };
        clamp(&mut self.hispeed, Self::HISPEED_MIN, Self::HISPEED_MAX, 1.0);
        clamp(
            &mut self.hispeedmargin,
            Self::HISPEEDMARGIN_MIN,
            Self::HISPEEDMARGIN_MAX,
            0.25,
        );
        clamp(&mut self.lanecover, 0.0, 1.0, 0.2);
        clamp(&mut self.lift, 0.0, 1.0, 0.1);
        clamp(&mut self.hidden, 0.0, 1.0, 0.1);
        clamp(&mut self.lanecovermarginlow, 0.0, 1.0, 0.001);
        clamp(&mut self.lanecovermarginhigh, 0.0, 1.0, 0.01);
        self.duration = self.duration.clamp(Self::DURATION_MIN, Self::DURATION_MAX);
        self.constant_fadein_time = self
            .constant_fadein_time
            .clamp(Self::CONSTANT_FADEIN_MIN, Self::CONSTANT_FADEIN_MAX);
        self.fixhispeed = self.fixhispeed.clamp(0, Self::FIX_HISPEED_MINBPM);
        self.note_visibility = self.note_visibility.clamp(0, 3);
        self.lanecoverswitchduration = self.lanecoverswitchduration.clamp(0, 1_000_000);
        // SCORE は選択できないので、保存されていても COMBO に戻す
        if self.judge_algorithm().index().is_none()
            || self.judge_algorithm().name() != self.judgetype
        {
            self.judgetype = JudgeAlgorithm::Combo.name().into();
        }
    }
}
