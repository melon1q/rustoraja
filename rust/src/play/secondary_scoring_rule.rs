use std::fmt;

use super::{BmsPlayerRule, GrooveGauge};

/// Registry of implemented rules that may run alongside beatoraja scoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecondaryScoringRule {
    Lr2,
    Pulsus,
    Raindrop,
    Bemuse,
    Angolmois,
    Beatoraja,
}

impl SecondaryScoringRule {
    pub const ALL: [Self; 6] = [
        Self::Lr2,
        Self::Pulsus,
        Self::Raindrop,
        Self::Bemuse,
        Self::Angolmois,
        Self::Beatoraja,
    ];

    const fn spec(self) -> (&'static str, &'static str, BmsPlayerRule) {
        match self {
            Self::Lr2 => ("lr2", "Lunatic Rave 2", BmsPlayerRule::LunaticRave2),
            Self::Pulsus => ("pulsus", "Pulsus", BmsPlayerRule::Pulsus),
            Self::Raindrop => ("raindrop", "raindrop", BmsPlayerRule::Raindrop),
            Self::Bemuse => ("bemuse", "Bemuse", BmsPlayerRule::Bemuse),
            Self::Angolmois => ("angolmois", "Angolmois (1 ms)", BmsPlayerRule::Angolmois),
            Self::Beatoraja => ("beatoraja", "beatoraja", BmsPlayerRule::Default),
        }
    }

    pub const fn id(self) -> &'static str {
        self.spec().0
    }

    pub const fn display_name(self) -> &'static str {
        self.spec().1
    }

    pub const fn score_rule(self) -> BmsPlayerRule {
        self.spec().2
    }

    pub fn by_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|rule| rule.id() == id)
    }

    pub fn database_suffix(self) -> String {
        format!("_{}", self.id())
    }

    /// Gauges whose result graphs are calculated by this rule.
    pub const fn supports_gauge_graph(self, gauge: usize) -> bool {
        use GrooveGauge as G;
        match self {
            Self::Lr2 => matches!(gauge, G::EASY | G::NORMAL | G::HARD | G::HAZARD),
            Self::Pulsus => matches!(gauge, G::EASY | G::NORMAL | G::HARD),
            Self::Angolmois => gauge == G::NORMAL,
            Self::Raindrop | Self::Bemuse | Self::Beatoraja => gauge <= G::EXHARDCLASS,
        }
    }
}

impl fmt::Display for SecondaryScoringRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.display_name())
    }
}
