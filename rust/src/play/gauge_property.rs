use GaugeModifier::{LimitIncrement, ModifyDamage, Total};

use crate::bms::model::{BmsModel, Mode};

/// ゲージの計算に使う譜面の値
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaugeChart {
    pub mode: Mode,
    pub total: f64,
    pub notes: usize,
}

impl From<&BmsModel> for GaugeChart {
    fn from(model: &BmsModel) -> Self {
        Self {
            mode: model.mode(),
            total: model.total,
            notes: model.total_notes(),
        }
    }
}

crate::gdx_json::serde_by_name!(GaugeProperty);

/// ゲージの仕様
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GaugeProperty {
    FiveKeys,
    SevenKeys,
    Pms,
    Keyboard,
    Lr2,
}

impl GaugeProperty {
    pub const ALL: [Self; 5] = [
        Self::FiveKeys,
        Self::SevenKeys,
        Self::Pms,
        Self::Keyboard,
        Self::Lr2,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::FiveKeys => "FIVEKEYS",
            Self::SevenKeys => "SEVENKEYS",
            Self::Pms => "PMS",
            Self::Keyboard => "KEYBOARD",
            Self::Lr2 => "LR2",
        }
    }

    /// ASSIST EASY, EASY, NORMAL, HARD, EXHARD, HAZARD, CLASS, EXCLASS, EXHARDCLASS の順
    pub const fn elements(self) -> &'static [GaugeElement; 9] {
        match self {
            Self::FiveKeys => &FIVE_KEYS,
            Self::SevenKeys => &SEVEN_KEYS,
            Self::Pms => &PMS,
            Self::Keyboard => &KEYBOARD,
            Self::Lr2 => &LR2,
        }
    }
}

/// 各ゲージの仕様
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GaugeElement {
    /// ゲージ増減補正タイプ
    pub modifier: Option<GaugeModifier>,
    /// ゲージの最小値
    pub min: f32,
    /// ゲージの最大値
    pub max: f32,
    /// ゲージの初期値
    pub init: f32,
    /// ゲージのボーダー値
    pub border: f32,
    /// 各判定のゲージ変化量。PG, GR, GD, BD, PR, MSの順
    pub value: [f32; 6],
    /// ゲージの減少補正テーブル。値がこれより小さいときの倍率
    pub guts: &'static [[f32; 2]],
}

const fn element(
    modifier: Option<GaugeModifier>,
    [min, max, init, border]: [f32; 4],
    value: [f32; 6],
    guts: &'static [[f32; 2]],
) -> GaugeElement {
    GaugeElement {
        modifier,
        min,
        max,
        init,
        border,
        value,
        guts,
    }
}

const HARD_GUTS: &[[f32; 2]] = &[
    [10.0, 0.4],
    [20.0, 0.5],
    [30.0, 0.6],
    [40.0, 0.7],
    [50.0, 0.8],
];
const CLASS_GUTS: &[[f32; 2]] = &[
    [5.0, 0.4],
    [10.0, 0.5],
    [15.0, 0.6],
    [20.0, 0.7],
    [25.0, 0.8],
];
const LR2_GUTS: &[[f32; 2]] = &[[30.0, 0.6]];

const FIVE_KEYS: [GaugeElement; 9] = [
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 50.0],
        [1.0, 1.0, 0.5, -1.5, -3.0, -0.5],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 75.0],
        [1.0, 1.0, 0.5, -1.5, -4.5, -1.0],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 75.0],
        [1.0, 1.0, 0.5, -3.0, -6.0, -2.0],
        &[],
    ),
    element(
        Some(LimitIncrement),
        [0.0, 100.0, 100.0, 0.0],
        [0.0, 0.0, 0.0, -5.0, -10.0, -5.0],
        &[],
    ),
    element(
        Some(LimitIncrement),
        [0.0, 100.0, 100.0, 0.0],
        [0.0, 0.0, 0.0, -10.0, -20.0, -10.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.0, 0.0, 0.0, -100.0, -100.0, -100.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.01, 0.01, 0.0, -0.5, -1.0, -0.5],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.01, 0.01, 0.0, -1.0, -2.0, -1.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.01, 0.01, 0.0, -2.5, -5.0, -2.5],
        &[],
    ),
];

const SEVEN_KEYS: [GaugeElement; 9] = [
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 60.0],
        [1.0, 1.0, 0.5, -1.5, -3.0, -0.5],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 80.0],
        [1.0, 1.0, 0.5, -1.5, -4.5, -1.0],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 80.0],
        [1.0, 1.0, 0.5, -3.0, -6.0, -2.0],
        &[],
    ),
    element(
        Some(LimitIncrement),
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.12, 0.03, -5.0, -10.0, -5.0],
        HARD_GUTS,
    ),
    element(
        Some(LimitIncrement),
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.06, 0.0, -8.0, -16.0, -8.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.06, 0.0, -100.0, -100.0, -10.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.12, 0.06, -1.5, -3.0, -1.5],
        CLASS_GUTS,
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.12, 0.03, -3.0, -6.0, -3.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.06, 0.0, -5.0, -10.0, -5.0],
        &[],
    ),
];

const PMS: [GaugeElement; 9] = [
    element(
        Some(Total),
        [2.0, 120.0, 30.0, 65.0],
        [1.0, 1.0, 0.5, -1.0, -2.0, -2.0],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 120.0, 30.0, 85.0],
        [1.0, 1.0, 0.5, -1.0, -3.0, -3.0],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 120.0, 30.0, 85.0],
        [1.0, 1.0, 0.5, -2.0, -6.0, -6.0],
        &[],
    ),
    element(
        Some(LimitIncrement),
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.12, 0.03, -5.0, -10.0, -10.0],
        HARD_GUTS,
    ),
    element(
        Some(LimitIncrement),
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.06, 0.0, -10.0, -15.0, -15.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.06, 0.0, -100.0, -100.0, -100.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.12, 0.06, -1.5, -3.0, -3.0],
        CLASS_GUTS,
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.12, 0.03, -3.0, -6.0, -6.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.06, 0.0, -5.0, -10.0, -10.0],
        &[],
    ),
];

const KEYBOARD: [GaugeElement; 9] = [
    element(
        Some(Total),
        [2.0, 100.0, 30.0, 50.0],
        [1.0, 1.0, 0.5, -1.0, -2.0, -1.0],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 70.0],
        [1.0, 1.0, 0.5, -1.0, -3.0, -1.0],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 70.0],
        [1.0, 1.0, 0.5, -2.0, -4.0, -2.0],
        &[],
    ),
    element(
        Some(LimitIncrement),
        [0.0, 100.0, 100.0, 0.0],
        [0.2, 0.2, 0.1, -4.0, -8.0, -4.0],
        HARD_GUTS,
    ),
    element(
        Some(LimitIncrement),
        [0.0, 100.0, 100.0, 0.0],
        [0.2, 0.1, 0.0, -6.0, -12.0, -6.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.2, 0.1, 0.0, -100.0, -100.0, -100.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.2, 0.2, 0.1, -1.5, -3.0, -1.5],
        CLASS_GUTS,
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.2, 0.2, 0.1, -3.0, -6.0, -3.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.2, 0.1, 0.0, -5.0, -10.0, -5.0],
        &[],
    ),
];

const LR2: [GaugeElement; 9] = [
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 60.0],
        [1.2, 1.2, 0.6, -3.2, -4.8, -1.6],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 80.0],
        [1.2, 1.2, 0.6, -3.2, -4.8, -1.6],
        &[],
    ),
    element(
        Some(Total),
        [2.0, 100.0, 20.0, 80.0],
        [1.0, 1.0, 0.5, -4.0, -6.0, -2.0],
        &[],
    ),
    element(
        Some(ModifyDamage),
        [0.0, 100.0, 100.0, 0.0],
        [0.1, 0.1, 0.05, -6.0, -10.0, -2.0],
        LR2_GUTS,
    ),
    element(
        Some(ModifyDamage),
        [0.0, 100.0, 100.0, 0.0],
        [0.1, 0.1, 0.05, -12.0, -20.0, -2.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.15, 0.06, 0.0, -100.0, -100.0, -10.0],
        &[],
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.10, 0.10, 0.05, -2.0, -3.0, -2.0],
        LR2_GUTS,
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.10, 0.10, 0.05, -6.0, -10.0, -2.0],
        LR2_GUTS,
    ),
    element(
        None,
        [0.0, 100.0, 100.0, 0.0],
        [0.10, 0.10, 0.05, -12.0, -20.0, -2.0],
        &[],
    ),
];

pub(super) const ANGOLMOIS: GaugeElement = element(
    None,
    [f32::MIN, 100.0, 50.0, 150.0 * 100.0 / 512.0],
    [0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
    &[],
);
pub(super) const PULSUS_DEFAULT: GaugeElement = element(
    None,
    [2.0, 100.0, 20.0, 80.0],
    [1.0, 1.0, 0.5, -2.0, -6.0, -2.0],
    &[],
);
pub(super) const PULSUS_EASY: GaugeElement = element(
    None,
    [2.0, 100.0, 20.0, 80.0],
    [1.0, 1.0, 0.5, -1.6, -4.8, -1.6],
    &[],
);
pub(super) const PULSUS_HARD: GaugeElement = element(
    None,
    [0.0, 100.0, 100.0, 2.0],
    [0.16, 0.16, 0.0, -5.0, -9.0, -5.0],
    &[],
);

/// ゲージ増減補正タイプ
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GaugeModifier {
    /// 回復量にTOTALを使用
    Total,
    /// TOTAL値によって回復量に制限をかける
    LimitIncrement,
    /// TOTAL値、総ノート数によってダメージ量を増加させる
    ModifyDamage,
}

impl GaugeModifier {
    /// `change` を譜面の TOTAL とノート数で補正する
    pub fn modify(self, change: f32, chart: &GaugeChart) -> f32 {
        let GaugeChart { total, notes, .. } = *chart;
        match self {
            Total if change > 0.0 => (f64::from(change) * total / notes as f64) as f32,
            LimitIncrement if change > 0.0 => {
                let limit = ((2.0 * total - 320.0) / notes as f64).min(f64::from(0.15_f32));
                change * (limit.max(0.0) as f32 / 0.15)
            }
            ModifyDamage if change < 0.0 => change * total_damage(total).max(notes_damage(notes)),
            _ => change,
        }
    }
}

fn total_damage(total: f64) -> f32 {
    const DAMAGE: [(f64, f32); 9] = [
        (240.0, 1.0),
        (230.0, 1.11),
        (210.0, 1.25),
        (200.0, 1.5),
        (180.0, 1.666),
        (160.0, 2.0),
        (150.0, 2.5),
        (130.0, 3.333),
        (120.0, 5.0),
    ];
    let damage = DAMAGE.iter().find(|&&(limit, _)| total >= limit);
    damage.map_or(10.0, |&(_, damage)| damage)
}

/// Short-chart damage measured in LR2 (PR #628).
fn notes_damage(notes: usize) -> f32 {
    let below = |limit: usize| (limit - notes) as f32;
    match notes {
        1000.. => 1.0,
        500.. => 1.0 + below(1000) * 0.002,
        250.. => 2.0 + below(500) * 0.004,
        125.. => 3.0 + below(250) * 0.008,
        60.. => 4.0 + below(125) / 65.0,
        30.. => 5.0 + below(60) / 15.0,
        20.. => 8.0 + below(30) * 0.2,
        _ => 10.0,
    }
}
