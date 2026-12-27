use crate::Validatable;

/// 譜面変更ログ
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PatternModifyLog {
    /// 対象の TimeLine の小節
    pub section: f64,
    /// 対象の TimeLine の各レーンのノーツ移動先
    pub modify: Option<Vec<i32>>,
}

impl Default for PatternModifyLog {
    fn default() -> Self {
        Self {
            section: -1.0,
            modify: None,
        }
    }
}

impl Validatable for PatternModifyLog {
    fn validate(&mut self) -> bool {
        self.section >= 0.0 && self.modify.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_section_and_lanes() {
        let valid = |section, modify| PatternModifyLog { section, modify }.validate();
        assert!(!PatternModifyLog::default().validate());
        assert!(valid(0.0, Some(vec![])) && valid(2.5, Some(vec![1, 0])));
        assert!(!valid(0.0, None) && !valid(-0.5, Some(vec![])) && !valid(f64::NAN, Some(vec![])));
    }
}
