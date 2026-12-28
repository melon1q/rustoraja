use beatoraja::launcher::{
    PRIMARY_RULES, secondary_rules, selected_primary_rule, set_secondary_rule,
};
use beatoraja::pattern::KeyModeConvert;
use beatoraja::play::{JudgeAlgorithm, TargetProperty};
use beatoraja::{PlayConfig, PlayerConfig};

use super::ui::{NOTE, Ui};
use super::{Launcher, MODES};

const OPTIONS: [&str; 10] = [
    "OFF",
    "MIRROR",
    "RANDOM",
    "R-RANDOM",
    "S-RANDOM",
    "SPIRAL",
    "H-RANDOM",
    "ALL-SCR",
    "RANDOM-EX",
    "S-RANDOM-EX",
];
const GAUGES: [&str; 6] = ["ASSIST EASY", "EASY", "NORMAL", "HARD", "EX-HARD", "HAZARD"];
const LONG_NOTES: [&str; 3] = ["LONG NOTE", "CHARGE NOTE", "HELL CHARGE NOTE"];
const FIX_HISPEED: [&str; 5] = ["OFF", "START BPM", "MAX BPM", "MAIN BPM", "MIN BPM"];
const JUDGE_ALGORITHMS: [&str; 3] = [
    "Combo get priority",
    "Score get priority",
    "Bottom notes get priority",
];
const AUTO_ADJUST: [&str; 5] = [
    "OFF",
    "Fast (10 notes)",
    "Standard (30 notes)",
    "Slow (100 notes)",
    "Once per song",
];
const AUTO_SHIFT: [&str; 5] = [
    "NONE",
    "CONTINUE",
    "SURVIVAL TO GROOVE",
    "BEST CLEAR",
    "SELECT TO UNDER",
];
const KEY_MODE_CONVERTS: [(KeyModeConvert, &str); 4] = [
    (KeyModeConvert::Off, "OFF"),
    (KeyModeConvert::SevenToNine, "7 to 9"),
    (KeyModeConvert::DoubleMirror, "DOUBLE MIRROR"),
    (KeyModeConvert::Battle, "BATTLE"),
];
const SEVEN_TO_NINE: [&str; 6] = [
    "SC1KEY2~8",
    "SC1KEY3~9",
    "SC2KEY3~9",
    "SC8KEY1~7",
    "SC9KEY1~7",
    "SC9KEY2~8",
];
const AUTO_SAVES: [&str; 11] = [
    "None",
    "Better Score",
    "Better or same Score",
    "Better Miss",
    "Better or same Miss",
    "Better Combo",
    "Better or same Combo",
    "Better Lamp",
    "Better or same Lamp",
    "Better Miss/Combo/Lamp",
    "Always",
];

impl Launcher {
    pub(super) fn play_page(&mut self, ui: &mut Ui<'_, '_>) {
        ui.title("Play Option");
        let player = &mut self.player;
        ui.columns(2);
        ui.choice("Mode", &mut self.play_mode, &MODES);
        let primary = selected_primary_rule(player, self.play_mode);
        let mut rule = primary;
        if ui.choice(
            "Primary scoring rule",
            &mut rule,
            &PRIMARY_RULES.map(|rule| (rule, rule.display_name())),
        ) {
            player.set_primary_scoring_rule(self.play_mode, rule);
        }

        play_config(ui, &mut player.play_config_mut(self.play_mode).playconfig);
        options(ui, player);
        assist(ui, player);

        ui.heading("Simultaneous scoring");
        ui.columns(2);
        for (rule, mut is_enabled) in secondary_rules(player, self.play_mode) {
            if ui.toggle(rule.display_name(), &mut is_enabled) {
                set_secondary_rule(player, rule, is_enabled);
            }
        }
        ui.note(
            "Other rules judge the same single song. Only the primary rule changes the gauge.",
            NOTE,
        );
        replay(ui, player);
        miscellaneous(ui, player);
    }
}

fn play_config(ui: &mut Ui<'_, '_>, config: &mut PlayConfig) {
    ui.heading("Lane settings of this mode");
    ui.columns(2);
    let range = PlayConfig::HISPEED_MIN..=PlayConfig::HISPEED_MAX;
    ui.float("HI-SPEED", &mut config.hispeed, range, 0.1);
    let range = PlayConfig::DURATION_MIN..=PlayConfig::DURATION_MAX;
    ui.int("Green Number", &mut config.duration, range, 1);
    ui.index("HI-SPEED fix", &mut config.fixhispeed, &FIX_HISPEED);
    let range = PlayConfig::HISPEEDMARGIN_MIN..=PlayConfig::HISPEEDMARGIN_MAX;
    ui.float("HI-SPEED margin", &mut config.hispeedmargin, range, 0.01);
    ui.toggle("HI-SPEED FIX Auto Adjust", &mut config.hispeedautoadjust);
    ui.tip(
        "Automatically adjust HI-SPEED FIX to current BPM when lanecover is adjusted during play. \
         (floating)",
    );
    ui.toggle(
        "START + Analog Scratch: HI-SPEED in 0.01 steps",
        &mut config.analog_scratch_hispeed,
    );
    ui.tip(
        "Applies when Lanecover, Lift, Hidden and HI-SPEED FIX Auto Adjust are all off. \
         Otherwise, START + Scratch adjusts those.",
    );
    ui.toggle("Enable Lanecover", &mut config.enablelanecover);
    ui.thousandths("Lanecover", &mut config.lanecover);
    ui.thousandths("Cover margin (low)", &mut config.lanecovermarginlow);
    ui.thousandths("Cover margin (high)", &mut config.lanecovermarginhigh);
    ui.int(
        "Margin switch (ms)",
        &mut config.lanecoverswitchduration,
        0..=1_000_000,
        1,
    );
    ui.tip("Lanecover margin switch duration (ms)");
    let current = JudgeAlgorithm::from_name(&config.judgetype).and_then(JudgeAlgorithm::index);
    if let Some(index) = ui.select("Judge algorithm", current, &JUDGE_ALGORITHMS) {
        config.judgetype = JudgeAlgorithm::SELECTABLE[index].name().into();
    }
    ui.toggle("Enable Lift", &mut config.enablelift);
    ui.thousandths("Lift", &mut config.lift);
    ui.toggle("Enable Hidden", &mut config.enablehidden);
    ui.thousandths("Hidden", &mut config.hidden);
    ui.toggle("Enable CONSTANT", &mut config.enable_constant);
    ui.enabled = config.enable_constant;
    let range = PlayConfig::CONSTANT_FADEIN_MIN..=PlayConfig::CONSTANT_FADEIN_MAX;
    ui.int(
        "Fade-in time (ms)",
        &mut config.constant_fadein_time,
        range,
        1,
    );
    ui.tip("CONSTANT fade-in time");
    ui.enabled = true;
}

fn options(ui: &mut Ui<'_, '_>, player: &mut PlayerConfig) {
    ui.heading("Play options");
    ui.columns(2);
    ui.index("Note modifier", &mut player.random, &OPTIONS);
    ui.index("Note modifier (2P)", &mut player.random2, &OPTIONS);
    let mut double = player.doubleoption();
    if ui.index("DP Option", &mut double, &["OFF", "FLIP"]) {
        player.set_doubleoption(double);
    }
    ui.index("Gauge type", &mut player.gauge, &GAUGES);
    ui.index("Long Note type", &mut player.lnmode, &LONG_NOTES);
    let targets = &player.targetlist;
    let current = targets.iter().position(|target| *target == player.targetid);
    let names = targets
        .iter()
        .map(|id| TargetProperty::from_id(id).name(|_| None));
    let names: Vec<_> = names.collect();
    if let Some(index) = ui.select("Target Score", current, &names) {
        player.targetid = targets[index].clone();
    }
    ui.index(
        "Gauge Auto Shift",
        &mut player.gauge_auto_shift,
        &AUTO_SHIFT,
    );
    ui.index(
        "Bottom Shiftable",
        &mut player.bottom_shiftable_gauge,
        &GAUGES[..3],
    );
    ui.tip("Bottom Shiftable Gauge (GAS)");
    let range = PlayerConfig::JUDGETIMING_MIN..=PlayerConfig::JUDGETIMING_MAX;
    ui.int("Notes timing offset", &mut player.judgetiming, range, 1);
    ui.tip("Notes Display Timing Offset (ms)");
    let mut adjust = player.notes_display_timing_auto_adjust_mode();
    if ui.index("Timing auto adjust", &mut adjust, &AUTO_ADJUST) {
        player.set_notes_display_timing_auto_adjust_mode(adjust);
    }
    ui.tip("Notes Display Timing Auto Adjust");
}

fn assist(ui: &mut Ui<'_, '_>, player: &mut PlayerConfig) {
    ui.heading("Assist options");
    ui.columns(2);
    ui.toggle("EXPAND JUDGE", &mut player.custom_judge);
    ui.enabled = player.custom_judge;
    ui.int(
        "LN margin (%)",
        &mut player.longnote_margin_rate,
        0..=400,
        25,
    );
    ui.tip("LN release margin rate (%). Custom Judge only.");
    let perfect = &mut player.key_judge_window_rate_perfect_great;
    ui.int("Key: PGREAT (%)", perfect, 25..=400, 25);
    let perfect = &mut player.scratch_judge_window_rate_perfect_great;
    ui.int("Scratch: PGREAT (%)", perfect, 25..=400, 25);
    for (label, value) in [
        ("Key: GREAT (%)", &mut player.key_judge_window_rate_great),
        (
            "Scratch: GREAT (%)",
            &mut player.scratch_judge_window_rate_great,
        ),
        ("Key: GOOD (%)", &mut player.key_judge_window_rate_good),
        (
            "Scratch: GOOD (%)",
            &mut player.scratch_judge_window_rate_good,
        ),
    ] {
        ui.int(label, value, 0..=400, 25);
    }
    ui.enabled = true;
    ui.toggle("BPM Guide", &mut player.bpmguide);
    let mode = ["OFF", "REMOVE", "ADD RANDOM", "ADD NEAR", "ADD ALL"];
    ui.index("Mine modify mode", &mut player.mine_mode, &mode);
    let mode = ["OFF", "REMOVE", "ADD"];
    ui.index("Scroll modify mode", &mut player.scroll_mode, &mode);
    let mode = ["OFF", "REMOVE", "ADD LN", "ADD CN", "ADD HCN", "ADD ALL"];
    ui.index("Long note modify", &mut player.longnote_mode, &mode);
    let rate = player.longnote_rate as f32;
    let shown = format!("{:.0} %", rate * 100.0);
    if let Some(rate) = ui.slider("Long note rate", rate, 0.0..=1.0, 0.0, &shown) {
        player.longnote_rate = f64::from(rate);
    }
    ui.tip("Long Note Modify Rate");
    let range = PlayerConfig::EXTRA_NOTE_DEPTH_MIN..=PlayerConfig::EXTRA_NOTE_DEPTH_MAX;
    ui.int("Extra note", &mut player.extranote_depth, range, 1);

    ui.heading("Key mode convert");
    ui.columns(2);
    let mut convert = player.key_mode_convert();
    if ui.choice("Key mode convert", &mut convert, &KEY_MODE_CONVERTS) {
        player.set_key_mode_convert(convert);
    }
    let mut scratch = player.double_mirror_scratch();
    let modes = ["Manual", "Auto (Assist Option)"];
    if ui.index("Double Mirror SC", &mut scratch, &modes) {
        player.set_double_mirror_scratch(scratch);
    }
    // The patterns are numbered from 1.
    let mut pattern = player.seven_to_nine_pattern() - 1;
    if ui.index("7 to 9", &mut pattern, &SEVEN_TO_NINE) {
        player.set_seven_to_nine_pattern(pattern + 1);
    }
    let kinds = [
        "1 Lane",
        "No Mashing (Assist Option)",
        "Alternation (Assist Option)",
    ];
    ui.index("SC Type", &mut player.seven_to_nine_type, &kinds);
}

fn replay(ui: &mut Ui<'_, '_>, player: &mut PlayerConfig) {
    ui.heading("Replay");
    ui.columns(2);
    for (index, condition) in player.autosavereplay.iter_mut().enumerate().take(4) {
        let label = format!("Auto save replay {}", index + 1);
        ui.index(&label, condition, &AUTO_SAVES);
    }
    ui.toggle("Save all play replays", &mut player.save_replay_log);
    ui.tip("Save a replay for every play under player/<player>/.");
}

fn miscellaneous(ui: &mut Ui<'_, '_>, player: &mut PlayerConfig) {
    ui.heading("Miscellaneous options");
    ui.columns(2);
    ui.toggle("Show hidden notes", &mut player.showhiddennote);
    ui.toggle("Show judge region", &mut player.showjudgearea);
    ui.toggle("Mark processed note", &mut player.markprocessednote);
    ui.toggle("WINDOW HOLD", &mut player.window_hold);
    ui.toggle("GUIDE SE", &mut player.guide_se);
    ui.enabled = player.guide_se;
    let timings = [(false, "End"), (true, "Start")];
    ui.choice("LN guide SE", &mut player.guide_se_at_ln_start, &timings);
    ui.enabled = true;
    ui.toggle("Chart Preview", &mut player.chart_preview);
    let range = PlayerConfig::HRAN_THRESHOLD_BPM_MIN..=PlayerConfig::HRAN_THRESHOLD_BPM_MAX;
    ui.int("H-RANDOM BPM", &mut player.hran_threshold_bpm, range, 1);
    ui.tip("H-RANDOM Threshold BPM");
    let range = PlayerConfig::EXIT_PRESS_DURATION_MIN..=PlayerConfig::EXIT_PRESS_DURATION_MAX;
    ui.int("Exit delay (ms)", &mut player.exit_press_duration, range, 1);
    ui.tip("START+SELECT Exit Delay");
}
