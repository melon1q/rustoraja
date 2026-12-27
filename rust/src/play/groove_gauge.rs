use super::gauge_property::{
    ANGOLMOIS, GaugeChart, GaugeElement, PULSUS_DEFAULT, PULSUS_EASY, PULSUS_HARD,
};
use super::{
    AngolmoisEngine, BmsPlayerRule, ChartParameters, GaugeProperty, LunaticRave2Rules,
    PulsusNoteRules,
};
use crate::bms::model::{BmsModel, TotalType};
use crate::course_data::CourseDataConstraint;
use crate::{ClearType, PlayerConfig};

/// プレイゲージ。全種類のゲージを同時に計算し、その1つを表示する
#[derive(Debug, Clone, PartialEq)]
pub struct GrooveGauge {
    original_type: usize,
    gauge_type: usize,
    gauges: Vec<Gauge>,
    rule: GaugeRule,
}

/// ゲージの切り替え方
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GaugeRule {
    Standard,
    /// Single-song gauge rules. Unsupported gauges retain their standard calculation.
    LunaticRave2,
    /// Pulsus's three BMS gauges. Other beatoraja gauge choices keep their existing behavior.
    Pulsus {
        primary_only: bool,
    },
    /// The single gauge occupies the NORMAL slot in play skins.
    Angolmois,
}

impl GrooveGauge {
    pub const ASSIST_EASY: usize = 0;
    pub const EASY: usize = 1;
    pub const NORMAL: usize = 2;
    pub const HARD: usize = 3;
    pub const EXHARD: usize = 4;
    pub const HAZARD: usize = 5;
    pub const CLASS: usize = 6;
    pub const EXCLASS: usize = 7;
    pub const EXHARDCLASS: usize = 8;

    fn new(gauge_type: usize, gauges: Vec<Gauge>, rule: GaugeRule) -> Self {
        Self {
            original_type: gauge_type,
            gauge_type,
            gauges,
            rule,
        }
    }

    /// Standard beatoraja gauge bank, including course gauge profiles.
    pub fn standard(chart: &GaugeChart, gauge_type: usize, property: GaugeProperty) -> Self {
        let gauges = property.elements().iter().enumerate();
        let gauges = gauges.map(|(i, element)| Gauge::standard(chart, element, i));
        Self::new(gauge_type, gauges.collect(), GaugeRule::Standard)
    }

    /// 段位ゲージかどうかと、ゲージの仕様を指定して作る。仕様が `None` ならモードに合ったもの
    pub fn with_property(
        chart: &GaugeChart,
        gauge_type: usize,
        is_course: bool,
        property: Option<GaugeProperty>,
    ) -> Self {
        let gauge_type = match gauge_type {
            _ if !is_course => gauge_type,
            ..=Self::NORMAL => Self::CLASS,
            Self::HARD => Self::EXCLASS,
            _ => Self::EXHARDCLASS,
        };
        let property = property.unwrap_or_else(|| BmsPlayerRule::for_mode(chart.mode).gauge());
        Self::standard(chart, gauge_type, property)
    }

    /// 選択中のルールのゲージを作る。`course` はコースの制約で、コースでなければ `None`
    pub fn for_rule(
        rule: BmsPlayerRule,
        model: &BmsModel,
        gauge_type: usize,
        chart: Option<&ChartParameters>,
        course: Option<&[CourseDataConstraint]>,
    ) -> Self {
        match (rule, chart) {
            (BmsPlayerRule::Pulsus, _) => Self::pulsus(model, gauge_type, chart, true),
            (BmsPlayerRule::Angolmois, _) => Self::angolmois(),
            (BmsPlayerRule::LunaticRave2, Some(chart)) => {
                Self::lunatic_rave2(model, gauge_type, chart)
            }
            _ => {
                let property = course
                    .unwrap_or_default()
                    .iter()
                    .rev()
                    .find_map(|constraint| constraint.gauge());
                Self::with_property(&model.into(), gauge_type, course.is_some(), property)
            }
        }
    }

    /// コースの前の曲の最後の値を引き継ぐ
    pub fn carry_over(&mut self, previous: &[Vec<f32>]) {
        for (gauge, log) in self.gauges.iter_mut().zip(previous) {
            if let Some(&value) = log.last() {
                gauge.set_value(value);
            }
        }
    }

    pub fn lunatic_rave2(model: &BmsModel, gauge_type: usize, chart: &ChartParameters) -> Self {
        let standard = GaugeChart::from(model);
        let notes = standard.notes;
        let rules = LunaticRave2Rules::new(chart, notes);
        let elements = GaugeProperty::Lr2.elements().iter().enumerate();
        let gauges = elements.map(|(i, element)| match rules.gauge_changes(i, notes) {
            Some(changes) => {
                let survival = matches!(i, Self::HARD | Self::HAZARD);
                Gauge::new(element, i, GaugeKind::LunaticRave2 { changes, survival })
            }
            None => Gauge::standard(&standard, element, i),
        });
        Self::new(gauge_type, gauges.collect(), GaugeRule::LunaticRave2)
    }

    pub fn pulsus(
        model: &BmsModel,
        gauge_type: usize,
        chart: Option<&ChartParameters>,
        primary_only: bool,
    ) -> Self {
        let is_counted = |note: &crate::bms::model::Note| {
            note.is_normal()
                || note
                    .long_note()
                    .is_some_and(|ln| !ln.end && ln.pair.is_some())
        };
        let count = model.lane_notes().filter(|note| is_counted(note)).count() as f64;
        // Unlike EX score, TOTAL recovery is divided by taps plus hold heads only.
        let default_total = (7.605 * count / (0.01 * count + 6.5)).max(260.0);
        let mut total = chart.map_or(model.total, |chart| chart.total);
        // In-game models have already had bmson TOTAL converted by BmsPlayerRule::validate.
        if model.total_type == TotalType::Bmson {
            total = if total > 0.0 {
                default_total * total / 100.0
            } else {
                default_total
            };
        }
        let gain = match count {
            0.0 => 0.0,
            _ if total > 0.0 => total / count,
            _ => default_total / count,
        };
        let standard = GaugeChart::from(model);
        let elements = GaugeProperty::SevenKeys.elements().iter().enumerate();
        let gauges = elements.map(|(i, element)| {
            let (element, gain) = match i {
                Self::NORMAL => (&PULSUS_DEFAULT, gain),
                Self::EASY => (&PULSUS_EASY, gain),
                Self::HARD => (&PULSUS_HARD, 1.0),
                _ => return Gauge::standard(&standard, element, i),
            };
            Gauge::new(element, i, GaugeKind::Pulsus { gain })
        });
        Self::new(
            gauge_type,
            gauges.collect(),
            GaugeRule::Pulsus { primary_only },
        )
    }

    pub fn angolmois() -> Self {
        let gauge = Gauge::new(
            &ANGOLMOIS,
            Self::NORMAL,
            GaugeKind::Angolmois { failed: false },
        );
        Self::new(Self::NORMAL, vec![gauge; 3], GaugeRule::Angolmois)
    }

    /// 値をエンジンに合わせる
    pub fn sync_angolmois(&mut self, engine: &AngolmoisEngine) {
        for gauge in &mut self.gauges {
            gauge.value = f64::from(engine.gauge()) * 100.0 / 512.0;
            gauge.kind = GaugeKind::Angolmois {
                failed: engine.is_failed(),
            };
        }
    }

    /// 判定に応じてゲージを更新する
    pub fn update(&mut self, judge: usize) {
        self.update_with_rate(judge, 1.0);
    }

    pub fn update_with_rate(&mut self, judge: usize, rate: f32) {
        for gauge in &mut self.gauges {
            gauge.update(judge, rate);
        }
    }

    /// 判定のずれも使ってゲージを更新する
    pub fn update_judgment(&mut self, judge: usize, note_minus_input_us: i64) {
        // An early LN release is scored as a miss but can use the early POOR gauge penalty.
        let is_early = note_minus_input_us > PulsusNoteRules::LATE_LIMIT_US
            && note_minus_input_us < PulsusNoteRules::EARLY_LIMIT_US;
        let pulsus_judge = if judge == 4 && is_early { 5 } else { judge };
        for gauge in &mut self.gauges {
            let is_pulsus = matches!(gauge.kind, GaugeKind::Pulsus { .. });
            gauge.update(if is_pulsus { pulsus_judge } else { judge }, 1.0);
        }
    }

    pub fn add_value(&mut self, value: f32) {
        for gauge in &mut self.gauges {
            gauge.set_value(gauge.value() + value);
        }
    }

    pub fn apply_mine(&mut self, damage: f64) {
        for gauge in &mut self.gauges {
            gauge.apply_mine(damage);
        }
    }

    pub fn value(&self) -> f32 {
        self.gauge().value()
    }

    /// 全てのゲージの値を変える
    pub fn set_value(&mut self, value: f32) {
        for gauge in &mut self.gauges {
            gauge.set_value(value);
        }
    }

    pub fn is_qualified(&self) -> bool {
        self.gauge().is_qualified()
    }

    pub fn is_failed(&self) -> bool {
        self.gauge().is_failed()
    }

    pub fn gauge_type(&self) -> usize {
        self.gauge_type
    }

    pub fn set_gauge_type(&mut self, gauge_type: usize) {
        self.gauge_type = gauge_type;
    }

    pub fn is_type_changed(&self) -> bool {
        self.original_type != self.gauge_type
    }

    pub fn is_course_gauge(&self) -> bool {
        (Self::CLASS..=Self::EXHARDCLASS).contains(&self.gauge_type)
    }

    pub fn clear_type(&self) -> ClearType {
        self.gauge().clear_type
    }

    /// 選択中のゲージ
    pub fn gauge(&self) -> &Gauge {
        &self.gauges[self.gauge_type]
    }

    pub fn gauges(&self) -> &[Gauge] {
        &self.gauges
    }

    pub fn gauges_mut(&mut self) -> &mut [Gauge] {
        &mut self.gauges
    }

    fn is_auto_shift_candidate(&self, gauge_type: usize) -> bool {
        let gauge = &self.gauges[gauge_type];
        gauge.value() > 0.0 && gauge.is_qualified()
    }

    /// GAUGE AUTO SHIFT で、今クリアできる一番上のゲージに切り替える。
    /// `best_clear` でなければ、選んだゲージより上にはしない
    pub fn select_auto_shift_gauge(&mut self, config: &PlayerConfig, best_clear: bool) {
        let gauge = config.gauge as usize;
        let bottom = config.bottom_shiftable_gauge as usize;
        match self.rule {
            GaugeRule::Angolmois => {}
            GaugeRule::LunaticRave2 => {
                let limit = if best_clear {
                    Self::HAZARD
                } else {
                    map_beatoraja_gauge(gauge)
                };
                let bottom = map_beatoraja_gauge(bottom).min(self.gauge_type);
                let order = [Self::HAZARD, Self::HARD, Self::NORMAL, Self::EASY];
                self.select_highest(&order, bottom, limit);
            }
            GaugeRule::Pulsus { primary_only: true } => {
                let limit = if best_clear { Self::HARD } else { gauge };
                let bottom = bottom.max(Self::EASY).min(self.gauge_type);
                self.select_highest(&[Self::HARD, Self::NORMAL, Self::EASY], bottom, limit);
            }
            GaugeRule::Standard
            | GaugeRule::Pulsus {
                primary_only: false,
            } => {
                let course = self.is_course_gauge();
                let limit = match (best_clear, course) {
                    (true, true) => Self::EXHARDCLASS,
                    (true, false) => Self::HAZARD,
                    (false, true) => (gauge.max(Self::NORMAL) + Self::CLASS - Self::NORMAL)
                        .min(Self::EXHARDCLASS),
                    (false, false) => gauge,
                };
                let bottom = if course {
                    Self::CLASS
                } else {
                    bottom.min(self.gauge_type)
                };
                let mut candidates = (bottom..=limit).rev();
                self.gauge_type = candidates
                    .find(|&candidate| self.is_auto_shift_candidate(candidate))
                    .unwrap_or(bottom);
            }
        }
    }

    /// 閉店の判定の前に、GAUGE AUTO SHIFT の設定に合わせてゲージを切り替える。`failed` は閉店の条件を満たしたか。
    /// 閉店するなら `true`
    pub fn update_auto_shift(&mut self, config: &PlayerConfig, failed: bool) -> bool {
        if self.rule == GaugeRule::Angolmois {
            return failed;
        }
        match config.gauge_auto_shift {
            PlayerConfig::GAUGEAUTOSHIFT_NONE => return failed,
            PlayerConfig::GAUGEAUTOSHIFT_SURVIVAL_TO_GROOVE => {
                if !self.is_course_gauge() && self.is_failed() {
                    self.gauge_type = Self::NORMAL;
                }
            }
            PlayerConfig::GAUGEAUTOSHIFT_BESTCLEAR => self.select_auto_shift_gauge(config, true),
            PlayerConfig::GAUGEAUTOSHIFT_SELECT_TO_UNDER => {
                self.select_auto_shift_gauge(config, false);
            }
            _ => {}
        }
        false
    }

    fn select_highest(&mut self, order: &[usize], bottom: usize, limit: usize) {
        let selected = order.iter().find(|&&candidate| {
            (bottom..=limit).contains(&candidate) && self.is_auto_shift_candidate(candidate)
        });
        self.gauge_type = selected.copied().unwrap_or(bottom);
    }
}

/// LR2 のルールで、beatoraja のゲージの代わりに使うゲージ
pub(crate) fn map_beatoraja_gauge(gauge_type: usize) -> usize {
    match gauge_type {
        GrooveGauge::ASSIST_EASY => GrooveGauge::EASY,
        GrooveGauge::EXHARD => GrooveGauge::HARD,
        gauge_type => gauge_type,
    }
}

/// 1種類のゲージ
#[derive(Debug, Clone, PartialEq)]
pub struct Gauge {
    value: f64,
    element: &'static GaugeElement,
    clear_type: ClearType,
    kind: GaugeKind,
}

#[derive(Debug, Clone, PartialEq)]
enum GaugeKind {
    Standard { changes: [f32; 6] },
    LunaticRave2 { changes: [f64; 6], survival: bool },
    Pulsus { gain: f64 },
    Angolmois { failed: bool },
}

impl Gauge {
    fn new(element: &'static GaugeElement, gauge_type: usize, kind: GaugeKind) -> Self {
        let clear_type = ClearType::from_gauge(gauge_type as i32);
        Self {
            value: element.init.into(),
            element,
            clear_type: clear_type.expect("every gauge has a clear type"),
            kind,
        }
    }

    fn standard(chart: &GaugeChart, element: &'static GaugeElement, gauge_type: usize) -> Self {
        let changes = element.value.map(|change| match element.modifier {
            Some(modifier) => modifier.modify(change, chart),
            None => change,
        });
        Self::new(element, gauge_type, GaugeKind::Standard { changes })
    }

    pub fn value(&self) -> f32 {
        self.value as f32
    }

    /// 丸める前の値
    pub fn raw_value(&self) -> f64 {
        self.value
    }

    /// 一度0になったゲージは変わらない
    pub fn set_value(&mut self, value: f32) {
        if self.value > 0.0 {
            self.set_clamped_value(value.into());
        }
    }

    fn set_clamped_value(&mut self, value: f64) {
        self.value = value.clamp(self.element.min.into(), self.element.max.into());
    }

    fn update(&mut self, judge: usize, rate: f32) {
        match self.kind {
            GaugeKind::Standard { changes } => {
                let mut change = changes[judge] * rate;
                if change < 0.0 {
                    let guts = self.element.guts.iter();
                    let guts = guts
                        .copied()
                        .find(|&[limit, _]| self.value < f64::from(limit));
                    change *= guts.map_or(1.0, |[_, rate]| rate);
                }
                self.set_value(self.value() + change);
            }
            GaugeKind::LunaticRave2 { .. } if self.value < 2.0 => self.value = 0.0,
            GaugeKind::LunaticRave2 { changes, survival } => {
                let mut change = changes[judge] * f64::from(rate);
                // The survival gauges' low-health correction uses the lower 2% step.
                if survival && change < 0.0 && self.value < 32.0 {
                    change *= 0.6;
                }
                self.set_clamped_value(self.value + change);
            }
            GaugeKind::Pulsus { gain } => {
                let gain = if judge < 3 { gain } else { 1.0 };
                let change = f64::from(self.element.value[judge]) * gain;
                self.set_clamped_value(self.value + change * f64::from(rate));
            }
            // AngolmoisEngine が計算する
            GaugeKind::Angolmois { .. } => {}
        }
    }

    fn apply_mine(&mut self, damage: f64) {
        match self.kind {
            // Mine damage bypasses the low-health correction.
            GaugeKind::LunaticRave2 { .. } => self.set_clamped_value(self.value - damage),
            _ => self.set_value(self.value() - damage as f32),
        }
    }

    pub fn is_qualified(&self) -> bool {
        !self.is_failed() && self.value >= f64::from(self.element.border)
    }

    pub fn is_failed(&self) -> bool {
        match self.kind {
            GaugeKind::LunaticRave2 { survival: true, .. } => self.value < 2.0,
            // Upstream does not implement instant failure. Only final qualification uses the border.
            GaugeKind::Pulsus { .. } => false,
            GaugeKind::Angolmois { failed } => failed,
            _ => self.value == 0.0,
        }
    }

    pub fn is_max(&self) -> bool {
        self.value == f64::from(self.element.max)
    }

    pub fn property(&self) -> &'static GaugeElement {
        self.element
    }
}
