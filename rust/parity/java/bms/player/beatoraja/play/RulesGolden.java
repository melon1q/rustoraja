package bms.player.beatoraja.play;

import java.util.Random;

import bms.model.BMSModel;
import bms.model.Mode;
import bms.model.TimeLine;
import bms.player.beatoraja.BMSPlayerMode;
import bms.player.beatoraja.ChartDump;
import bms.player.beatoraja.CourseData.CourseDataConstraint;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.PlayerConfig;
import bms.player.beatoraja.PlayerResource;
import bms.player.beatoraja.SampleChart;
import bms.player.beatoraja.input.KeyInputLog;
import bms.player.beatoraja.input.KeyboardQueueTestSupport;
import bms.player.beatoraja.play.BMSPlayerRule.ChartParameters;
import bms.player.beatoraja.select.DifficultyFilter;
import bms.player.beatoraja.song.SongData;

/** Rules, gauges and what is calculated from a chart before playing it. */
public final class RulesGolden {
    private static final Mode[] MODES = {Mode.BEAT_5K, Mode.BEAT_7K, Mode.BEAT_10K, Mode.BEAT_14K, Mode.POPN_5K, Mode.POPN_9K,
            Mode.KEYBOARD_24K, Mode.KEYBOARD_24K_DOUBLE};

    public static void write(Golden g) {
        tables(g);
        for (int i = 0; i < 240; i++) {
            var r = new Random(g.random.nextLong());
            var chart = i % 3 == 0 ? SampleChart.odd(r) : SampleChart.playable(r, MODES[r.nextInt(MODES.length)],
                    1 + r.nextInt(r.nextInt(4) == 0 ? 60 : 9), 0.01 + r.nextDouble() * 0.3);
            chart.write(g);
            try {
                chart(g, r, chart);
            } catch (Exception e) {
                throw new RuntimeException(e);
            }
        }
    }

    private static void tables(Golden g) {
        for (var p : GaugeProperty.values())
            for (int i = 0; i < p.values.length; i++) {
                var e = p.values[i];
                var guts = new StringBuilder("[");
                for (float[] gut : e.guts) guts.append(gut[0]).append(':').append(gut[1]).append(';');
                g.line("gauge_element", p.ordinal(), i, "=", e.min, e.max, e.init, e.border, e.value, guts);
            }
        for (var rule : BMSPlayerRule.values())
            g.line("rule", rule.ordinal(), "=", rule.name(), rule.gauge.ordinal(), rule.judge.ordinal());
        for (var rule : SecondaryScoringRule.values()) {
            boolean[] graphs = new boolean[9];
            for (int i = 0; i < graphs.length; i++) graphs[i] = rule.supportsGaugeGraph(i);
            g.line("secondary_rule", rule.ordinal(), "=", rule.id(), rule.toString(), rule.scoreRule().name(), rule.databaseSuffix(), graphs);
        }
        for (var c : CourseDataConstraint.values()) g.line("constraint", c.ordinal(), "=", c.name(), c.name, c.type);
        for (Mode mode : Mode.values()) {
            var lanes = new LaneProperty(mode);
            g.line("lanes", mode.name(), 0, "=", lanes(lanes));
            boolean swapped = lanes.swapPlayerSides();
            g.line("lanes", mode.name(), 1, "=", swapped, lanes(lanes));
        }
        for (int i = 0; i < 300; i++) {
            var config = new PlayerConfig();
            var r = g.random;
            int[] rates = new int[7];
            for (int j = 0; j < 7; j++) rates[j] = r.nextInt(3) == 0 ? 99 + r.nextInt(4) : 100;
            config.setCustomJudge(r.nextInt(4) > 0);
            config.setKeyJudgeWindowRatePerfectGreat(rates[0]);
            config.setKeyJudgeWindowRateGreat(rates[1]);
            config.setKeyJudgeWindowRateGood(rates[2]);
            config.setScratchJudgeWindowRatePerfectGreat(rates[3]);
            config.setScratchJudgeWindowRateGreat(rates[4]);
            config.setScratchJudgeWindowRateGood(rates[5]);
            config.setLongnoteMarginRate(rates[6]);
            var rule = SecondaryScoringRule.values()[r.nextInt(3) == 0 ? r.nextInt(6) : 5];
            boolean allowed = r.nextInt(4) > 0, custom = r.nextInt(4) > 0;
            int assist = r.nextInt(3) == 0 ? r.nextInt(4) : 0;
            var result = ScoringEligibility.resolve(rule, config, allowed, assist, custom);
            g.line("eligibility", rule.ordinal(), config.isCustomJudge(), rates, allowed, assist, custom, "=",
                    result.updateScore(), result.assist());
        }
        for (int i = 0; i < 400; i++) {
            int rank = g.random.nextInt(7) - 1, notes = g.random.nextInt(g.random.nextInt(3) == 0 ? 130 : 1200);
            double total = g.random.nextInt(4) == 0 ? g.random.nextDouble() : g.random.nextInt(700);
            var rules = new LunaticRave2Rules(new ChartParameters(rank, total), notes);
            int[] judges = new int[40];
            boolean[] flags = new boolean[80];
            long[] times = new long[40];
            for (int j = 0; j < judges.length; j++) times[j] = g.random.nextInt(j % 4 == 0 ? 2400 : 260) - (j % 4 == 0 ? 1200 : 130);
            for (int j = 0; j < judges.length; j++) {
                judges[j] = rules.judge(times[j]);
                flags[j * 2] = rules.isEarlyLongNoteRelease(1000, 1000 - times[j]);
                flags[j * 2 + 1] = rules.isLate(1000 + times[j], 1_000_400, j % 2 == 0) || rules.isMinePress(1000, 1_000_000 + times[j] * 999);
            }
            var changes = new double[4][];
            int[] types = {GrooveGauge.EASY, GrooveGauge.NORMAL, GrooveGauge.HARD, GrooveGauge.HAZARD};
            for (int j = 0; j < 4; j++) changes[j] = rules.gaugeChanges(types[j], notes);
            g.line("lr2", rank, total, notes, times, "=", judges, flags, rules.judgeArea(), rules.missAtMs(12_345_678, true),
                    rules.missAtMs(12_345_678, false), changes[0], changes[1], changes[2], changes[3]);
        }
    }

    private static String lanes(LaneProperty lanes) {
        return java.util.Arrays.toString(lanes.getKeyLaneAssign()).replace(" ", "") + java.util.Arrays.deepToString(lanes.getLaneKeyAssign()).replace(" ", "")
                + java.util.Arrays.toString(lanes.getLaneScratchAssign()).replace(" ", "") + java.util.Arrays.toString(lanes.getLaneSkinOffset()).replace(" ", "")
                + java.util.Arrays.toString(lanes.getLanePlayer()).replace(" ", "") + java.util.Arrays.deepToString(lanes.getScratchKeyAssign()).replace(" ", "");
    }

    private static void chart(Golden g, Random r, SampleChart chart) throws Exception {
        BMSModel model = chart.decode();
        var parameters = ChartParameters.fromBms(model);
        var moved = new StringBuilder("[");
        for (TimeLine tl : model.getAllTimeLines()) {
            long time = parameters.noteTimes().get(tl.getMicroTime() + 5000, 5000);
            if (time != tl.getMicroTime() + 5000) moved.append(tl.getMicroTime()).append(':').append(time).append(';');
        }
        g.line("parameters", "=", parameters.rank(), parameters.total(), parameters.noteTimes().leadMs(), moved);
        if (model.getMode().player == 2)
            for (int player = 0; player < 2; player++) {
                var side = BattleSides.gaugeModel(model, player, Mode.BEAT_7K);
                g.line("battle", player, "=", BattleSides.notes(model, player), side.getTotal(), side.getTotalNotes(), side.getMode().name());
            }
        var log = new StringBuilder();
        for (var key : KeyInputLog.createAutoplayLog(model)) log.append(key.getTime()).append(',').append(key.getKeycode()).append(',').append(key.isPressed() ? 1 : 0).append(';');
        g.line("autoplay", "=", log.length(), ChartDump.hash(log.toString()));

        BMSPlayerRule requested = r.nextInt(5) == 0 ? BMSPlayerRule.Pulsus : BMSPlayerRule.LunaticRave2;
        for (int i = 0; i < 4; i++) {
            Mode original = r.nextInt(3) == 0 ? MODES[r.nextInt(MODES.length)] : model.getMode();
            var play = r.nextInt(4) == 0 ? BMSPlayerMode.PRACTICE : BMSPlayerMode.PLAY;
            boolean course = r.nextInt(4) == 0;
            int gauge = r.nextInt(7);
            g.line("select", requested.ordinal(), original.name(), play == BMSPlayerMode.PLAY, course, gauge, "=",
                    BMSPlayerRule.select(requested, model, original, play, course, gauge, parameters).name());
        }
        BMSPlayerRule.validate(model);
        g.line("validate", "=", model.getJudgerank(), model.getTotal(), model.getTotalNotes());

        if (r.nextBoolean()) for (int i = 0; i < 6; i++) gauge(g, r, model, parameters, i);
        song(g, r, chart);
        angolmois(g, r, model);
    }

    private static void gauge(Golden g, Random r, BMSModel model, ChartParameters parameters, int kind) throws Exception {
        var config = new PlayerConfig();
        var resource = KeyboardQueueTestSupport.allocate(PlayerResource.class);
        KeyboardQueueTestSupport.set(resource, PlayerResource.class, "chartRuleParameters", parameters);
        var rule = new BMSPlayerRule[] {BMSPlayerRule.LunaticRave2, BMSPlayerRule.Pulsus, BMSPlayerRule.Raindrop}[kind % 3];
        int type = switch (kind % 3) {
            case 0 -> new int[] {GrooveGauge.EASY, GrooveGauge.NORMAL, GrooveGauge.HARD, GrooveGauge.HAZARD}[r.nextInt(4)];
            case 1 -> 1 + r.nextInt(3);
            default -> r.nextInt(6);
        };
        AbstractGrooveGauge gauge;
        if (kind % 3 == 2) {
            // beatoraja's own gauges, in a course or not
            int grade = r.nextInt(3) == 0 ? 1 : 0;
            var property = r.nextInt(3) == 0 ? null : GaugeProperty.values()[r.nextInt(5)];
            gauge = GrooveGauge.create(model, type, grade, property);
            g.line("gauge_property", type, grade, property == null ? "null" : property.ordinal(), "=", state(gauge));
        } else if (kind == 4) {
            gauge = new PulsusGrooveGauge(model, type, null);
            g.line("gauge_pulsus", type, "=", state(gauge));
        } else {
            gauge = AbstractGrooveGauge.create(model, type, resource, rule);
            g.line("gauge_rule", rule.ordinal(), type, "=", state(gauge));
        }
        for (int i = 0; i < 25; i++) {
            boolean good = r.nextInt(3) > 0;
            switch (r.nextInt(12)) {
                case 0 -> {
                    float value = r.nextInt(5) == 0 ? r.nextFloat() * 110 : r.nextFloat() * 8 - 4;
                    gauge.addValue(value);
                    g.line("gauge_add", value, "=", state(gauge));
                }
                case 1 -> {
                    double damage = r.nextInt(6) == 0 ? r.nextInt(1296) / 2.0 : r.nextInt(12);
                    gauge.applyMine(damage);
                    g.line("gauge_mine", damage, "=", state(gauge));
                }
                case 2 -> {
                    float value = r.nextFloat() * 120 - 5;
                    if (r.nextBoolean()) continue;
                    gauge.setValue(value);
                    g.line("gauge_set", value, "=", state(gauge));
                }
                case 3 -> {
                    int judge = r.nextInt(6);
                    float rate = r.nextFloat() * 2;
                    gauge.update(judge, rate);
                    g.line("gauge_rate", judge, rate, "=", state(gauge));
                }
                case 4, 5 -> {
                    config.setGauge(r.nextInt(6));
                    config.setBottomShiftableGauge(r.nextInt(3));
                    boolean best = r.nextBoolean();
                    gauge.selectAutoShiftGauge(config, best);
                    g.line("gauge_shift", config.getGauge(), config.getBottomShiftableGauge(), best, "=", state(gauge));
                }
                default -> {
                    int judge = good ? r.nextInt(3) : 3 + r.nextInt(3);
                    long delta = r.nextInt(500_000) - 250_000;
                    int count = r.nextInt(12) == 0 ? 80 : 1 + r.nextInt(4);
                    for (int j = 0; j < count; j++) gauge.updateJudgment(judge, delta);
                    g.line("gauge_judge", judge, delta, count, "=", state(gauge));
                }
            }
        }
    }

    private static String state(AbstractGrooveGauge gauge) {
        var text = new StringBuilder();
        for (int i = 0; i < gauge.getGaugeTypeLength(); i++) {
            var item = gauge.getGauge(i);
            text.append(String.format("%016x", Double.doubleToRawLongBits(item.value))).append(item.isFailed() ? 'f' : '-')
                    .append(item.isQualified() ? 'q' : '-').append(item.isMax() ? 'm' : '-');
        }
        return gauge.getType() + ":" + gauge.getClearType().name() + ":" + (gauge.isTypeChanged() ? 1 : 0) + (gauge.isCourseGauge() ? 1 : 0) + ":"
                + String.format("%08x", Float.floatToRawIntBits(gauge.getValue())) + ":" + ChartDump.hash(text.toString());
    }

    /** The port has empty strings instead of null. */
    private static String text(String value) {
        return value == null ? "" : value;
    }

    private static void song(Golden g, Random r, SampleChart chart) {
        boolean text = r.nextBoolean();
        var song = new SongData(chart.decode(), text);
        g.line("song", text, "=", ChartDump.hash(song.getFullTitle() + "\n" + song.getFullArtist() + "\n" + text(song.getGenre()) + "\n" + text(song.getPreview())),
                song.getMd5().isEmpty() ? "-" : song.getMd5(), song.getSha256(), song.getLevel(), song.getMode(), song.getDifficulty(), song.getJudge(),
                song.getMinbpm(), song.getMaxbpm(), song.getFeature(), song.getLength(), song.getNotes(), song.getContent(), song.getCharthash(), song.validate());
        var info = song.getInformation();
        g.line("info", "=", info == null ? "null" : info.getN() + "," + info.getLn() + "," + info.getS() + "," + info.getLs() + "," + info.validate() + ","
                + ChartDump.bits(info.getDensity()) + "," + ChartDump.bits(info.getPeakdensity()) + "," + ChartDump.bits(info.getEnddensity()) + ","
                + ChartDump.bits(info.getTotal()) + "," + ChartDump.bits(info.getMainbpm()),
                info == null ? "null" : ChartDump.hash(info.getDistribution()), info == null ? "null" : info.getSpeedchange().length() < 100 ? info.getSpeedchange() : ChartDump.hash(info.getSpeedchange()),
                info == null ? "null" : info.getLanenotes());
        boolean[] filters = new boolean[DifficultyFilter.values().length];
        for (int i = 0; i < filters.length; i++) filters[i] = DifficultyFilter.values()[i].matches(song);
        g.line("difficulty", "=", filters);
    }

    private static void angolmois(Golden g, Random r, BMSModel model) {
        AngolmoisEngine engine;
        try {
            engine = AngolmoisChart.create(model);
        } catch (Exception e) {
            g.line("angolmois", "-", "=", e instanceof NumberFormatException || e instanceof IndexOutOfBoundsException ? "invalid" : e.getMessage());
            return;
        }
        var ids = new java.util.IdentityHashMap<Object, String>();
        for (TimeLine tl : model.getAllTimeLines())
            for (int lane = 0; lane < tl.getLaneCount(); lane++) {
                if (tl.getNote(lane) != null) ids.put(tl.getNote(lane), "n" + lane + ":" + tl.getMicroTime());
                if (tl.getHiddenNote(lane) != null) ids.put(tl.getHiddenNote(lane), "h" + lane + ":" + tl.getMicroTime());
            }
        var calls = new StringBuilder();
        engine.listener = new AngolmoisEngine.Listener() {
            public void judge(AngolmoisEngine.ChartObject o, int grade, double signedMs, long frameUs, boolean vanish) {
                calls.append('j').append(ids.get(o.note)).append(',').append(grade).append(',').append(ChartDump.bits(signedMs)).append(';');
            }
            public void release(AngolmoisEngine.ChartObject o) { calls.append('r').append(ids.get(o.note)).append(';'); }
            public void sound(AngolmoisEngine.ChartObject o) { calls.append('s').append(ids.get(o.note)).append(';'); }
        };
        int[] inputs = new int[60];
        for (int i = 0; i < inputs.length; i++) inputs[i] = r.nextInt(9) * 100_000 + r.nextInt(90_000);
        long now = 0;
        String gauge = "";
        try {
            for (int i = 0; i < inputs.length; i++) {
                now += inputs[i] % 100_000;
                engine.offer(inputs[i] / 100_000, i % 3 != 2, now);
                engine.advance(now);
            }
            engine.advance(now + 20_000_000);
            var bank = new AngolmoisGrooveGauge();
            bank.sync(engine);
            gauge = state(bank);
        } catch (ArithmeticException e) {
            // Charts with nothing but mines divide by zero
            g.line("angolmois", "-", "=", "divided_by_zero");
            return;
        }
        g.line("angolmois", inputs, "=", engine.notes, engine.maxScore, engine.score, engine.gauge, engine.originDelayUs, gauge, ChartDump.hash(calls.toString()));
    }
}
