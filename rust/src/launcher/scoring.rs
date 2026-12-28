use crate::PlayerConfig;
use crate::bms::model::Mode;
use crate::play::SecondaryScoringRule as Rule;

/// 主ルールに選べるもの。ゲージを持たないルールは選べない
pub const PRIMARY_RULES: [Rule; 4] = [Rule::Beatoraja, Rule::Lr2, Rule::Pulsus, Rule::Angolmois];

/// 選べないルールが保存されていれば、beatoraja のルールとみなす
pub fn selected_primary_rule(player: &PlayerConfig, mode: Mode) -> Rule {
    let rule = player.primary_scoring_rule(mode);
    { PRIMARY_RULES.into_iter() }
        .find(|&other| other == rule)
        .unwrap_or(Rule::Beatoraja)
}

/// 同時に計算できるルールと、選ばれているかどうか。主ルールは除く
pub fn secondary_rules(player: &PlayerConfig, mode: Mode) -> Vec<(Rule, bool)> {
    let primary = selected_primary_rule(player, mode);
    let enabled = player.secondary_scoring_rule_ids();
    let rules = Rule::ALL.into_iter();
    rules
        .filter(|&rule| rule != Rule::Beatoraja && rule != primary)
        .map(|rule| (rule, enabled.iter().any(|id| id == rule.id())))
        .collect()
}

pub fn set_secondary_rule(player: &mut PlayerConfig, rule: Rule, is_enabled: bool) {
    let mut ids = player.secondary_scoring_rule_ids().to_vec();
    ids.retain(|id| id != rule.id());
    if is_enabled {
        ids.push(rule.id().into());
    }
    player.set_secondary_scoring_rule_ids(&ids);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_without_a_gauge_are_only_secondary() {
        let mut player = PlayerConfig::default();
        player.set_primary_scoring_rule(Mode::Beat7K, Rule::Bemuse);
        assert_eq!(
            selected_primary_rule(&player, Mode::Beat7K),
            Rule::Beatoraja
        );
        player.set_primary_scoring_rule(Mode::Beat7K, Rule::Lr2);
        assert_eq!(selected_primary_rule(&player, Mode::Beat7K), Rule::Lr2);
        assert_eq!(
            selected_primary_rule(&player, Mode::Beat5K),
            Rule::Beatoraja
        );

        set_secondary_rule(&mut player, Rule::Lr2, true);
        set_secondary_rule(&mut player, Rule::Bemuse, true);
        let rules = secondary_rules(&player, Mode::Beat7K);
        assert!(rules.contains(&(Rule::Bemuse, true)) && rules.contains(&(Rule::Pulsus, false)));
        // the primary rule is hidden, but its selection remains
        assert!(!rules.iter().any(|(rule, _)| *rule == Rule::Lr2));
        assert!(secondary_rules(&player, Mode::Beat5K).contains(&(Rule::Lr2, true)));
        set_secondary_rule(&mut player, Rule::Bemuse, false);
        assert_eq!(player.secondary_scoring_rule_ids(), ["lr2"]);
    }
}
