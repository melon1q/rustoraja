package bms.player.beatoraja.pattern;

import java.util.Arrays;
import java.util.logging.Handler;
import java.util.logging.Level;
import java.util.logging.LogRecord;
import java.util.logging.Logger;

import bms.model.BMSModel;
import bms.model.Mode;
import bms.player.beatoraja.ChartDump;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.PlayerConfig;
import bms.player.beatoraja.ReplayData;
import bms.player.beatoraja.SampleChart;
import bms.player.beatoraja.play.ChartScoringPlan;

/** What the chart options do to charts */
public final class PatternGolden {
    private static int playable;
    /** The last modifier threw an exception. */
    private static boolean failed;

    private PatternGolden() {
    }

    public static void write(Golden g) {
        for (var option : Random.values()) g.line("option", option.ordinal(), "=", option.unit.ordinal(), option.isScratchLaneModify);
        for (var mode : Mode.values())
            for (int id = -1; id < 11; id++) g.line("option_of", id, mode.name(), "=", Random.getRandom(id, mode).ordinal());
        for (int i = 0; i < 60; i++) {
            var chart = i % 5 == 4 ? SampleChart.odd(g.random)
                    : SampleChart.playable(g.random, Mode.values()[i % Mode.values().length], 2 + g.random.nextInt(5), 0.02 + g.random.nextDouble() * 0.2);
            chart.write(g);
            options(g, chart);
            others(g, chart);
        }
        for (int i = 0; i < 10; i++) {
var chart = chords(g.random, 2 + i / 3);
            chart.write(g);
            playable(g, chart);
        }
    }

    private static PatternModifier modifier(Random option, int player, Mode mode, PlayerConfig config) {
        return switch (option) {
            case MIRROR -> new LaneShuffleModifier.LaneMirrorShuffleModifier(player, false);
            case MIRROR_EX -> new LaneShuffleModifier.LaneMirrorShuffleModifier(player, true);
            case ROTATE -> new LaneShuffleModifier.LaneRotateShuffleModifier(player, false);
            case ROTATE_EX -> new LaneShuffleModifier.LaneRotateShuffleModifier(player, true);
            case RANDOM -> new LaneShuffleModifier.LaneRandomShuffleModifier(player, false);
            case RANDOM_EX -> new LaneShuffleModifier.LaneRandomShuffleModifier(player, true);
            case CROSS -> new LaneShuffleModifier.LaneCrossShuffleModifier(player, false);
            case FLIP -> new LaneShuffleModifier.PlayerFlipModifier();
            case BATTLE -> new LaneShuffleModifier.PlayerBattleModifier();
            case IDENTITY, RANDOM_PLAYABLE -> null;
            default -> new NoteShuffleModifier(option, player, mode, config);
        };
    }

    private static void line(Golden g, BMSModel model, PatternModifier modifier, Object... args) {
        String result;
        int assist = 0;
        failed = false;
        try {
            modifier.modify(model);
            assist = modifier.getAssistLevel().ordinal();
            result = ChartDump.hash(ChartDump.timelines(model));
        } catch (RuntimeException e) {
            result = "throws";
            failed = true;
        }
        var all = Arrays.copyOf(args, args.length + 3);
        all[args.length] = "=";
        all[args.length + 1] = assist;
        all[args.length + 2] = result;
        g.line(all);
    }

    private static void options(Golden g, SampleChart chart) {
        var mode = chart.decode().getMode();
        for (var option : Random.values()) {
            for (int j = 0; j < (option.unit == RandomUnit.NOTE ? 4 : 2); j++) {
                int player = g.random.nextInt(mode.player);
                int bpm = new int[] {-1, 0, 60, 120, 240}[g.random.nextInt(5)];
                var config = new PlayerConfig();
                config.setHranThresholdBPM(bpm);
                var modifier = modifier(option, player, mode, config);
                if (modifier == null) continue;
                long seed = g.random.nextInt(65536 * 256);
                modifier.setSeed(seed);
                var model = chart.decode();
                line(g, model, modifier, "modify", option.ordinal(), player, bpm, seed);
                if (modifier instanceof LaneShuffleModifier lanes) {
                    String pattern;
                    try {
                        pattern = Arrays.toString(lanes.getRandomPattern(mode)).replace(" ", "");
                    } catch (RuntimeException e) {
                        pattern = "throws";
                    }
                    g.line("pattern", option.ordinal(), player, seed, "=", lanes.isToDisplay(), pattern);
                }
                // Another option on the result, as with FLIP
                if (g.random.nextInt(3) == 0 && !failed) {
                    var second = new NoteShuffleModifier(Random.S_RANDOM, player, mode, config);
                    second.setSeed(seed + 1);
                    line(g, model, second, "again", player, bpm, seed + 1);
                }
            }
        }
    }

    private static void others(Golden g, SampleChart chart) {
        var r = g.random;
        var mode = chart.decode().getMode();
        for (int j = 0; j < 3; j++) {
            int[] lanes = r.nextBoolean() ? mode.scratchKey : new int[] {r.nextInt(mode.key), r.nextInt(mode.key)};
            int margin = r.nextBoolean() ? 0 : r.nextInt(300);
            line(g, chart.decode(), new AutoplayModifier(lanes, margin), "autoplay", lanes, margin);
            int start = r.nextInt(5000);
            int end = r.nextInt(12000);
            int gauge = r.nextInt(6);
            var practice = chart.decode();
            line(g, practice, new PracticeModifier(start, end, gauge), "practice", start, end, gauge);
            g.line("total", "=", ChartDump.bits(practice.getTotal()));
        }
        for (int convert = 0; convert < 4; convert++) {
            for (int j = 0; j < (convert == 1 && mode == Mode.BEAT_7K ? 20 : 2); j++) {
                int pattern = r.nextInt(8);
                int type = r.nextInt(3);
                int scratch = r.nextInt(2);
                int bpm = r.nextInt(4) * 60;
                var setting = new KeyModeConvert.Setting(KeyModeConvert.values()[convert], pattern, type, scratch);
                var model = chart.decode();
                line(g, model, new ModeModifier(setting, bpm), "convert", convert, pattern, type, scratch, bpm);
                g.line("mode", "=", model.getMode().name());
            }
        }
        for (int j = 0; j < 8; j++) {
            var settings = new ReplayData.ChartModifiers();
            settings.seed = r.nextLong();
            settings.scrollMode = r.nextInt(3);
            settings.scrollSection = 1 + r.nextInt(4);
            settings.scrollRate = r.nextDouble();
            settings.longnoteMode = r.nextInt(6);
            settings.longnoteRate = r.nextDouble();
            settings.mineMode = r.nextInt(5);
            settings.extranoteDepth = r.nextInt(3);
            settings.extranoteScratch = r.nextBoolean();
            var model = chart.decode();
            var assist = new StringBuilder();
            String hash;
            try {
                for (var modifier : ChartScoringPlan.modifiers(settings)) {
                    modifier.modify(model);
                    assist.append(modifier.getAssistLevel().ordinal());
                }
                hash = ChartDump.hash(ChartDump.timelines(model));
            } catch (RuntimeException e) {
                hash = "throws";
            }
            g.line("plan", settings.seed, settings.scrollMode, settings.scrollSection, settings.scrollRate, settings.longnoteMode, settings.longnoteRate,
                    settings.mineMode, settings.extranoteDepth, settings.extranoteScratch, "=", "[" + assist, hash);
        }
        var model = chart.decode();
        var logs = new java.util.ArrayList<PatternModifyLog>();
        for (var tl : model.getAllTimeLines()) {
            if (r.nextBoolean()) continue;
            int[] lanes = r.ints(r.nextInt(mode.key + 1), 0, mode.key).toArray();
            logs.add(new PatternModifyLog(tl.getSection(), lanes));
            g.line("log", ChartDump.bits(tl.getSection()), lanes);
        }
        PatternModifier.modify(model, logs);
        g.line("logs", "=", ChartDump.hash(ChartDump.timelines(model)));
    }

    /** A chart for 9 keys with a few notes at a time */
    private static SampleChart chords(java.util.Random r, int notes) {
        var text = new StringBuilder("#PLAYER 1\n#BPM 150\n");
        String[] lanes = "11,12,13,14,15,22,23,24,25".split(",");
        for (int measure = 0; measure < 12; measure++) {
            int first = r.nextInt(10);
            for (int i = 0, lane = first; i < notes && lane < 9; i++, lane += 1 + r.nextInt(2)) {
                boolean isLong = r.nextInt(4) == 0;
                text.append(String.format("#%03d%s:%s\n", measure, isLong ? "" + (char) (lanes[lane].charAt(0) + 4) + lanes[lane].charAt(1) : lanes[lane],
                        isLong ? "0101" : "0102"));
            }
        }
        return new SampleChart(false, "a.pms", text.toString().getBytes(java.nio.charset.StandardCharsets.US_ASCII), 0, new int[0]);
    }

    private static void playable(Golden g, SampleChart chart) {
        var modifier = new LaneShuffleModifier.LanePlayableRandomShuffleModifier(0, false);
        var model = chart.decode();
        var logger = Logger.getGlobal();
        var level = logger.getLevel();
        var handler = new Handler() {
            @Override
            public void publish(LogRecord record) {
                playable = Integer.parseInt(record.getMessage().replaceAll("\\D", ""));
            }

            @Override
            public void flush() {
            }

            @Override
            public void close() {
            }
        };
        logger.setLevel(Level.INFO);
        logger.setUseParentHandlers(false);
        logger.addHandler(handler);
        modifier.modify(model);
        logger.removeHandler(handler);
        logger.setUseParentHandlers(true);
        logger.setLevel(level);
        g.line("playable", modifier.getRandomPattern(Mode.POPN_9K), "=", playable, modifier.getAssistLevel().ordinal());
    }
}
