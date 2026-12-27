package bms.player.beatoraja.play;

import java.lang.reflect.Proxy;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Comparator;
import java.util.List;
import java.util.Random;
import java.util.stream.IntStream;

import com.badlogic.gdx.utils.FloatArray;

import bms.model.BMSModel;
import bms.model.BMSModelUtils;
import bms.model.LongNote;
import bms.model.Mode;
import bms.model.Note;
import bms.player.beatoraja.AudioConfig;
import bms.player.beatoraja.BMSPlayerMode;
import bms.player.beatoraja.ChartDump;
import bms.player.beatoraja.Config;
import bms.player.beatoraja.CourseData;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.MainController;
import bms.player.beatoraja.MainState;
import bms.player.beatoraja.PlayerConfig;
import bms.player.beatoraja.PlayerResource;
import bms.player.beatoraja.SampleChart;
import bms.player.beatoraja.ScoreData;
import bms.player.beatoraja.TimerManager;
import bms.player.beatoraja.audio.AudioDriver;
import bms.player.beatoraja.input.BMSPlayerInputProcessor;
import bms.player.beatoraja.input.KeyboardQueueTestSupport;

/** Whole plays by the judges of every rule, with everything they show, sound and count */
public final class JudgeRunGolden {
    private static final int STEPS_PER_LINE = 12;

    private JudgeRunGolden() {
    }

    public static void write(Golden g) {
        try {
            for (int run = 0; run < 110; run++) play(g, run);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    /** An input at a time in microseconds */
    private record Input(long time, int key, boolean pressed) {
    }

    private static void play(Golden g, int run) throws Exception {
        Random r = g.random;
        // 0: standard rule, 1-5: other rules, 6: autoplay, 7: battle
        int kind = run % 11 < 8 ? run % 11 : 0;
        Mode mode = switch (kind) {
            case 1, 2, 5 -> Mode.BEAT_7K;
            case 7 -> r.nextBoolean() ? Mode.BEAT_14K : Mode.BEAT_10K;
            default -> Mode.values()[r.nextInt(Mode.values().length)];
        };
        var chart = SampleChart.playable(r, mode, 2 + r.nextInt(3), 0.02 + r.nextDouble() * 0.15);
        var model = chart.decode();
        if (kind == 7 && model.getMode().player != 2) return;
        boolean angolmois = kind == 5;
        if (angolmois) {
            try {
                if (AngolmoisChart.create(model).notes == 0) return;
            } catch (java.io.IOException | RuntimeException e) {
                return;
            }
        }
        chart.write(g);
        var rule = switch (kind) {
            case 1 -> BMSPlayerRule.LunaticRave2;
            case 2 -> BMSPlayerRule.Pulsus;
            case 3 -> BMSPlayerRule.Raindrop;
            case 4 -> BMSPlayerRule.Bemuse;
            case 5 -> BMSPlayerRule.Angolmois;
            default -> BMSPlayerRule.getBMSPlayerRule(model.getMode());
        };
        int gauge = angolmois ? AbstractGrooveGauge.NORMAL : r.nextInt(6);
        int autoShift = r.nextInt(5);
        int[] rates = {25 + r.nextInt(300), r.nextInt(300), r.nextInt(200), 25 + r.nextInt(300), r.nextInt(300), r.nextInt(200), r.nextInt(500)};
        boolean custom = r.nextInt(3) == 0, guide = r.nextBoolean();
        int adjust = r.nextInt(5), constraint = r.nextInt(6), regions = r.nextInt(4), bomb = r.nextInt(5);
        String algorithm = JudgeAlgorithm.values()[r.nextInt(4)].name();
        int courseCombo = r.nextInt(4) == 0 ? r.nextInt(200) : -1;
        boolean secondary = kind != 6 && kind != 7 && constraint > 1;
        var fixture = new Fixture(model, chart.bmson(), rule, kind == 6, kind == 7);
        int keyCount = fixture.player.lanes.getKeyLaneAssign().length;
        int[] queued = r.nextInt(4) == 0 ? new int[0]
                : IntStream.range(0, keyCount).filter(key -> run % 3 > 0 || key % 2 == 0).toArray();
        g.line("run", rule.name(), kind == 6, kind == 7, gauge, autoShift, custom, rates, guide, adjust, constraint, regions, bomb, algorithm, courseCombo,
                secondary, queued);
        var config = fixture.config;
        config.setGauge(gauge);
        config.setGaugeAutoShift(autoShift);
        config.setCustomJudge(custom);
        config.setKeyJudgeWindowRatePerfectGreat(rates[0]);
        config.setKeyJudgeWindowRateGreat(rates[1]);
        config.setKeyJudgeWindowRateGood(rates[2]);
        config.setScratchJudgeWindowRatePerfectGreat(rates[3]);
        config.setScratchJudgeWindowRateGreat(rates[4]);
        config.setScratchJudgeWindowRateGood(rates[5]);
        config.setLongnoteMarginRate(rates[6]);
        config.setGuideSEAtLNStart(guide);
        config.setNotesDisplayTimingAutoAdjust(adjust > 0);
        config.setNotesDisplayTimingAutoAdjustSpeed(Math.max(0, adjust - 1));
        config.getPlayConfig(model.getMode()).getPlayconfig().setJudgetype(algorithm);
        config.setSecondaryScoringRuleIds(new String[] {"lr2", "pulsus", "raindrop", "bemuse", "angolmois", "beatoraja"});
        if (constraint < 2) {
            var course = new CourseData();
            course.setConstraint(new CourseData.CourseDataConstraint[] {
                    constraint == 0 ? CourseData.CourseDataConstraint.NO_GOOD : CourseData.CourseDataConstraint.NO_GREAT});
            set(fixture.resource, PlayerResource.class, "coursedata", course);
        }
        set(fixture.player.skin, PlaySkin.class, "judgeregion", regions);
        set(fixture.player.skin, PlaySkin.class, "judgetimer", bomb);
        if (courseCombo >= 0) {
            fixture.resource.setGauge(new FloatArray[0]);
            fixture.resource.setCombo(courseCombo);
            fixture.resource.setMaxcombo(courseCombo + 7);
        }
        // The primary rule is not run again.
        var primary = switch (kind) {
            case 1 -> SecondaryScoringRule.LR2;
            case 2 -> SecondaryScoringRule.PULSUS;
            case 5 -> SecondaryScoringRule.ANGOLMOIS;
            default -> SecondaryScoringRule.BEATORAJA;
        };
        set(fixture.resource, PlayerResource.class, "primaryScoringSelection", new PrimaryScoringSelection(primary, primary, ""));
        long end = model.getLastNoteMilliTime() * 1000 + 1_500_000;
        fixture.init(queued);
        var group = secondary ? SecondaryJudgingGroup.create(fixture.player, model, fixture.resource, end - 200_000) : null;
        g.line("start", "=", group != null, fixture.judge.getScoreData().getNotes(), fixture.judge.getTimingJudgeArea(), fixture.resource.getMarginTime());
        var inputs = kind == 6 ? new ArrayList<Input>() : inputs(r, fixture, model);
        long now = 0;
        int index = 0;
        var steps = new StringBuilder();
        var states = new StringBuilder();
        int count = 0;
        while (now < end) {
            long previous = now;
            now += r.nextInt(200) == 0 ? 150_000 : 1 + r.nextInt(30_000);
            steps.append(count % STEPS_PER_LINE == 0 ? "" : ";").append(now);
            for (; index < inputs.size() && inputs.get(index).time <= now; index++) {
                // Threads can deliver inputs a little late
                var input = inputs.get(index);
                long time = !angolmois && r.nextInt(30) == 0 ? Math.max(0, input.time - 40_000) : Math.max(previous, input.time);
                fixture.input.setKeyState(input.key, input.pressed, time);
                steps.append('/').append(input.key).append(input.pressed ? '+' : '-').append(time);
            }
            fixture.now = now;
            fixture.timer.update();
            if (kind == 6 && count % 2 == 0) fixture.judge.updateAutoplay(now);
            else fixture.judge.update(now, group);
            boolean failed = BMSPlayer.updateGaugeAutoShift(fixture.gauge, config, fixture.gauge.isFailed());
            states.append(now).append(failed ? " failed" : "").append('\n');
            fixture.state(states);
            if (++count % STEPS_PER_LINE == 0 || now >= end) {
                g.line("play", steps.toString(), "=", ChartDump.hash(states.toString()));
                steps.setLength(0);
                states.setLength(0);
            }
        }
        fixture.judge.completeScoreStatistics();
        fixture.judge.finishTimingAutoAdjust();
        g.line("end", "=", ChartDump.hash(fixture.result()));
        if (group != null) for (var result : group.finish(true)) g.line("secondary", result.rule().id(), "=", ChartDump.hash(secondary(fixture, result)));
        if (group != null) g.line("secondary_end");
    }

    /** What a player of varying skill does */
    private static List<Input> inputs(Random r, Fixture fixture, BMSModel model) {
        var inputs = new ArrayList<Input>();
        double spread = 5_000 + r.nextInt(60_000), skipped = r.nextDouble() * 0.2;
        int[][] keys = fixture.player.lanes.getLaneKeyAssign();
        long last = 0;
        for (var tl : model.getAllTimeLines()) {
            for (int lane = 0; lane < model.getMode().key; lane++) {
                var note = tl.getNote(lane);
                last = tl.getMicroTime();
                if (note == null || note instanceof LongNote ln && ln.isEnd() || r.nextDouble() < skipped) continue;
                int key = keys[lane][r.nextInt(keys[lane].length)];
                long press = tl.getMicroTime() + (long) (r.nextGaussian() * spread);
                long release = press + 20_000 + r.nextInt(80_000);
                if (note instanceof LongNote ln && ln.getPair() != null) {
                    release = ln.getPair().getMicroTime() + (long) (r.nextGaussian() * spread);
                    if (r.nextInt(8) == 0) release = press + (long) ((release - press) * r.nextDouble());
                    int other = keys[lane][keys[lane].length - 1];
                    if (other != key && r.nextInt(4) > 0) {
                        // Back spin scratch
                        long turn = release;
                        inputs.add(new Input(turn, other, true));
                        inputs.add(new Input(turn + 50_000, other, false));
                        if (r.nextInt(3) > 0) release -= r.nextInt(40_000) - 20_000;
                    }
                    if (r.nextInt(5) == 0) {
                        long half = press + (release - press) / 2;
                        inputs.add(new Input(half, key, false));
                        inputs.add(new Input(half + r.nextInt(300_000), key, true));
                    }
                }
                inputs.add(new Input(press, key, true));
                inputs.add(new Input(release, key, false));
            }
        }
        for (int i = r.nextInt(20); i > 0; i--) {
            long time = r.nextInt((int) last + 1);
            int key = r.nextInt(fixture.player.lanes.getKeyLaneAssign().length);
            // POPN_5K has the keys of 9 lanes, and the original throws for the others.
            if (fixture.player.lanes.getKeyLaneAssign()[key] >= model.getMode().key) continue;
            inputs.add(new Input(time, key, true));
            inputs.add(new Input(time + r.nextInt(200_000), key, false));
        }
        inputs.removeIf(input -> input.time < 0);
        inputs.sort(Comparator.comparingLong(Input::time));
        return inputs;
    }

    private static String secondary(Fixture f, SecondaryJudgingGroup.Result result) {
        var j = result.judgment();
        var text = new StringBuilder();
        text.append(j.outcome()).append(' ').append(j.passed()).append(' ').append(j.exScore()).append(' ').append(j.maxCombo()).append(' ')
                .append(j.judgeCounts()).append(' ').append(j.gaugeType()).append(' ').append(Float.floatToIntBits(j.gaugeValue())).append(' ')
                .append(j.notes()).append(' ').append(j.minbp()).append(' ').append(j.clear()).append(' ').append(j.nativeScore()).append(' ')
                .append(j.nativeMaxScore()).append(' ').append(j.gaugeChanged()).append('\n');
        var history = j.gaugeHistory();
        text.append(Arrays.toString(history.timesUs().toArray())).append(' ').append(history.durationUs()).append(' ').append(history.gauge().getType()).append('\n');
        for (var values : history.values()) text.append(bits(values.toArray())).append('\n');
        var m = j.metadata();
        text.append(m.avgjudge()).append(' ').append(m.totalDuration()).append(' ').append(m.judgeAlgorithm()).append(' ').append(m.rule()).append(' ')
                .append(m.playmode()).append(' ').append(Arrays.toString(m.progressMaxima())).append('\n');
        var timing = f.resource.getScoringTiming(result.rule().id());
        text.append(Arrays.toString(timing.timings())).append(Arrays.toString(timing.judgeArea())).append('\n');
        return text.toString();
    }

    private static String bits(float[] values) {
        return Arrays.toString(IntStream.range(0, values.length).map(i -> Float.floatToIntBits(values[i])).toArray());
    }

    private static void set(Object target, Class<?> owner, String name, Object value) throws Exception {
        KeyboardQueueTestSupport.set(target, owner, name, value);
    }

    private static final class Fixture {
        final BMSModel model;
        final BMSPlayerRule rule;
        final PlayerConfig config = new PlayerConfig();
        final PlayerResource resource;
        final Player player;
        final TimerManager timer;
        final BMSPlayerInputProcessor input;
        final KeyPressLog log = new KeyPressLog();
        final StringBuilder events = new StringBuilder();
        AbstractJudgeManager judge;
        AbstractGrooveGauge gauge;
        long now;

        Fixture(BMSModel model, boolean bmson, BMSPlayerRule rule, boolean autoplay, boolean battle) throws Exception {
            this.model = model;
            this.rule = rule;
            var chart = bmson ? null : BMSPlayerRule.ChartParameters.fromBms(model);
            long margin = BMSModelUtils.setStartNoteTime(model, 1000);
            BMSPlayerRule.validate(model);
            var settings = new Config();
            settings.setAudioConfig(new AudioConfig());
            input = KeyboardQueueTestSupport.input(config.getPlayConfig(model.getMode()).getKeyboardConfig());
            var audio = (AudioDriver) Proxy.newProxyInstance(AudioDriver.class.getClassLoader(), new Class<?>[] {AudioDriver.class}, (proxy, method, values) -> {
                // The end of a long note whose start was not pressed. The drivers of the original throw then.
                boolean missing = values != null && values.length > 0 && values[0] == null;
                if (!missing) switch (method.getName()) {
                    case "play", "stop", "setVolume" -> {
                        events.append(method.getName());
                        for (var value : values) {
                            if (value instanceof Note note) events.append(' ').append(name(note));
                            else if (value instanceof Integer || value instanceof Boolean) events.append(' ').append(value);
                            else if (method.getName().equals("setVolume")) events.append(' ').append((float) value > 0);
                        }
                        events.append('\n');
                    }
                    default -> {
                    }
                }
                if (method.getReturnType() == boolean.class) return false;
                if (method.getReturnType() == float.class) return 1f;
                return null;
            });
            var controller = KeyboardQueueTestSupport.allocate(MainController.class);
            set(controller, MainController.class, "input", input);
            set(controller, MainController.class, "audio", audio);
            set(controller, MainController.class, "config", settings);
            set(controller, MainController.class, "player", config);
            resource = KeyboardQueueTestSupport.allocate(PlayerResource.class);
            set(resource, PlayerResource.class, "config", settings);
            set(resource, PlayerResource.class, "pconfig", config);
            set(resource, PlayerResource.class, "orgmode", model.getMode());
            set(resource, PlayerResource.class, "mode", autoplay ? BMSPlayerMode.AUTOPLAY : BMSPlayerMode.PLAY);
            set(resource, PlayerResource.class, "chartRuleParameters", chart);
            set(resource, PlayerResource.class, "marginTime", margin);
            player = KeyboardQueueTestSupport.allocate(Player.class);
            timer = new TimerManager(() -> now * 1000);
            timer.setMainState(null);
            set(player, MainState.class, "main", controller);
            set(player, MainState.class, "timer", timer);
            set(player, MainState.class, "resource", resource);
            player.skin = KeyboardQueueTestSupport.allocate(PlaySkin.class);
            set(player, MainState.class, "skin", player.skin);
            player.fixture = this;
            player.lanes = new LaneProperty(model.getMode());
            player.battle = battle;
            player.keys = KeyboardQueueTestSupport.allocate(KeyInput.class);
            player.keys.fixture = this;
        }

        void init(int[] queued) throws Exception {
            input.beginInputJudge(queued, null, true);
            int type = config.getGauge();
            player.gauges = new AbstractGrooveGauge[player.battle ? 2 : 1];
            for (int i = 0; i < player.gauges.length; i++) player.gauges[i] = AbstractGrooveGauge.create(model, type, resource, rule);
            gauge = player.gauges[0];
            judge = player.judge = AbstractJudgeManager.create(player, rule);
            judge.setKeyPressLog(log);
            judge.init(model, resource);
        }

        static String name(Note note) {
            return note.getClass().getSimpleName().charAt(0) + "" + note.getMicroTime();
        }

        void state(StringBuilder s) {
            s.append(events);
            events.setLength(0);
            for (int id = 0; id < TimerManager.timerCount; id++) if (timer.isTimerOn(id)) s.append(id).append(':').append(timer.getMicroTimer(id)).append(' ');
            s.append('\n');
            for (int player = 0; player < (judge.isBattle() ? 2 : 1); player++) {
                var score = judge.getScoreData(player);
                s.append(score.getExscore()).append(' ').append(score.getPassnotes()).append(' ').append(score.getCombo()).append(' ').append(score.getRuleScore())
                        .append(' ').append(judge.getCombo(player));
                for (int i = 0; i < 12; i++) s.append(' ').append(score.getJudgeCount(i / 2, i % 2 == 0));
                var gauge = this.player.getGauge(player);
                s.append(' ').append(gauge.getType());
                for (int i = 0; i < gauge.getGaugeTypeLength(); i++) s.append(' ').append(Float.floatToIntBits(gauge.getValue(i)));
                s.append('\n');
            }
            s.append(judge.getCourseCombo()).append(' ').append(judge.getCourseMaxcombo()).append(' ').append(judge.playEnd(now / 1000, 5000)).append(' ')
                    .append(config.getJudgetiming()).append(' ').append(judge.getRecentJudgesIndex()).append('\n');
            for (int i = 0; i < 4; i++) {
                s.append(judge.getNowJudge(i)).append(' ').append(judge.getNowCombo(i)).append(' ').append(judge.getRecentJudgeMicroTiming(i)).append(' ');
                for (boolean scratch : new boolean[] {false, true}) {
                    var split = judge.getSplitJudgement(i, scratch);
                    if (split != null) s.append(split.rank()).append(',').append(split.timingMs());
                    s.append(' ');
                }
            }
            s.append('\n');
            for (int lane = 0; lane < model.getMode().key; lane++) {
                var processing = judge.getProcessingLongNote(lane);
                var passing = judge.getPassingLongNote(lane);
                s.append(processing != null ? name(processing) : "-").append(' ').append(passing != null ? name(passing) : "-").append(' ')
                        .append(judge.getHellChargeJudge(lane)).append(' ');
            }
            s.append('\n');
            for (int player = 0; player < 2; player++) {
                for (int offset = 0; offset < 30; offset++) s.append(judge.getJudge(bms.player.beatoraja.skin.SkinPropertyMapper.keyJudgeValueId(player, offset))).append(' ');
            }
            s.append('\n').append(Arrays.toString(judge.getAutoPresstime()).replace("-9223372036854775808", "-")).append('\n');
        }

        String result() {
            var s = new StringBuilder();
            for (int player = 0; player < (judge.isBattle() ? 2 : 1); player++) {
                ScoreData score = judge.getScoreData(player);
                s.append(Arrays.toString(judge.getGhost(player))).append(' ').append(score.getAvgjudge()).append(' ').append(score.getTotalDuration()).append(' ')
                        .append(score.getJudgeAlgorithm()).append(' ').append(score.getRule()).append(' ').append(score.getRuleMaxScore()).append(' ')
                        .append(score.getSha256()).append(' ').append(Arrays.toString(score.decodeGhost())).append('\n');
            }
            for (var tl : model.getAllTimeLines()) {
                for (int lane = 0; lane < model.getMode().key; lane++) {
                    var note = tl.getNote(lane);
                    if (note != null) s.append(name(note)).append(' ').append(note.getState()).append(' ').append(note.getMicroPlayTime()).append('\n');
                }
            }
            s.append(Arrays.toString(judge.getTimingData().timings())).append(' ').append(config.getJudgetiming()).append(' ').append(judge.getCompletedComboClear()).append('\n');
            log.drain(0);
            for (int lane = 0; lane < log.getLaneCount(); lane++) {
                s.append(log.getLanePlayer(lane)).append(' ').append(log.getLaneOffset(lane)).append(' ').append(log.getPressCount(lane));
                for (int slot = 0; slot < KeyPressLog.SLOTS; slot++) {
                    if (log.getPressTime(lane, slot) == Long.MIN_VALUE) continue;
                    s.append(' ').append(log.getPressTime(lane, slot)).append(',').append(log.getReleaseTime(lane, slot)).append(',')
                            .append(log.getJudge(lane, slot)).append(',').append(log.getFastMicro(lane, slot));
                }
                s.append('\n');
            }
            return s.toString();
        }
    }

    private static final class Player extends BMSPlayer {
        Fixture fixture;
        PlaySkin skin;
        LaneProperty lanes;
        AbstractGrooveGauge[] gauges;
        KeyInput keys;
        AbstractJudgeManager judge;
        boolean battle;

        private Player() {
            super(null, null);
        }

        @Override
        public void update(int judgement, long time) {
            gauges[0].updateJudgment(judgement, judge.lastJudgmentDelta());
            fixture.events.append("judge 0 ").append(judgement).append(' ').append(time).append(' ').append(judge.getScoreData().getRuleScore()).append(' ')
                    .append(judge.getCombo()).append('\n');
        }

        @Override
        void updateBattle2P(int judgement, long time) {
            gauges[1].updateJudgment(judgement, judge.lastJudgmentDelta());
            fixture.events.append("judge 1 ").append(judgement).append(' ').append(time).append(' ').append(judge.getScoreData(1).getRuleScore()).append(' ')
                    .append(judge.getCombo(1)).append('\n');
        }

        @Override
        protected boolean autoplayPresses(Note note) {
            return note.getMicroTime() / 1000 % 11 != 0;
        }

        @Override
        public boolean isBattle() {
            return battle;
        }

        @Override
        public LaneProperty getLaneProperty() {
            return lanes;
        }

        @Override
        public AbstractGrooveGauge getGauge() {
            return gauges[0];
        }

        @Override
        public AbstractGrooveGauge getGauge(int player) {
            return gauges[player];
        }

        @Override
        public KeyInputProccessor getKeyinput() {
            return keys;
        }

        @Override
        public AbstractJudgeManager getJudgeManager() {
            return judge;
        }
    }

    private static final class KeyInput extends KeyInputProccessor {
        Fixture fixture;

        private KeyInput() {
            super(null, null);
        }

        @Override
        public void inputKeyOn(int lane) {
            fixture.events.append("press ").append(lane).append('\n');
        }
    }
}
