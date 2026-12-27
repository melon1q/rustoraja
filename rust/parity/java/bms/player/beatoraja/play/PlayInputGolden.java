package bms.player.beatoraja.play;

import static bms.player.beatoraja.input.KeyboardQueueTestSupport.allocate;
import static bms.player.beatoraja.input.KeyboardQueueTestSupport.set;

import java.lang.reflect.Field;
import java.util.ArrayList;

import bms.model.*;
import bms.player.beatoraja.*;
import bms.player.beatoraja.input.*;
import bms.player.beatoraja.input.keyboard.KeyBoardInputProcesseor.ControlKeys;
import bms.player.beatoraja.play.LaneGolden.Player;
import bms.player.beatoraja.skin.SkinProperty;

/**
 * Random input for the practice settings and for the controls during play. They read the system clock, so
 * instead of waiting the recorder moves the times they have stored into the past.
 */
public final class PlayInputGolden {
    private static final Mode[] MODES = {Mode.BEAT_7K, Mode.BEAT_14K, Mode.POPN_9K, Mode.BEAT_5K, Mode.BEAT_10K,
            Mode.KEYBOARD_24K, Mode.KEYBOARD_24K_DOUBLE, Mode.POPN_5K};
    private static final int[] DELAYS = {0, 0, 30, 100, 100, 400, 700};

    public static void write(Golden g) {
        try {
            for (int run = 0; run < 48; run++) {
                var mode = MODES[run % MODES.length];
                practice(g, mode);
                controls(g, mode, run);
                // The original fails with an array index for the lanes of 5K pop'n charts
                timers(g, mode == Mode.POPN_5K ? Mode.POPN_9K : mode);
            }
            for (int run = 0; run < 12; run++) scratch(g, run);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static Object get(Object value, Class<?> type, String name) throws Exception {
        Field field = type.getDeclaredField(name);
        field.setAccessible(true);
        return field.get(value);
    }

    private static void age(Object value, String name, int delay) throws Exception {
        long time = (Long) get(value, value.getClass(), name);
        if (time > 0) set(value, value.getClass(), name, time - delay);
    }

    private static BMSPlayerInputProcessor input(Mode mode) throws Exception {
        var input = KeyboardQueueTestSupport.input(new PlayerConfig().getPlayConfig(mode).getKeyboardConfig());
        var type = BMSPlayerInputProcessor.class;
        set(input, type, "analogScroll", true);
        set(input, type, "lastAnalogValue", new float[256]);
        set(input, type, "analogLastResetTime", new long[256]);
        return input;
    }

    /** Changes a few keys, or turns an analog scratch. */
    private static void change(Golden g, BMSPlayerInputProcessor input, Mode mode, int delay, boolean[] controls) throws Exception {
        var r = g.random;
        int keys = Math.min(mode.key + 2 * mode.player, 60);
        long[] times = (long[]) get(input, BMSPlayerInputProcessor.class, "analogLastResetTime");
        for (int i = 0; i < times.length; i++) if (times[i] > 0) times[i] -= delay;
        for (int i = r.nextInt(3); i > 0; i--) {
            int key = r.nextInt(keys);
            boolean pressed = r.nextInt(5) < 2;
            input.setKeyState(key, pressed, 0);
            g.line("key", key, pressed);
        }
        for (int i = r.nextInt(3); i > 0; i--) {
            int key = r.nextInt(keys);
            boolean analog = r.nextInt(6) > 0;
            float value = r.nextInt(200) / 100f - 1;
            input.setAnalogState(key, analog, value);
            g.line("analog", key, analog, value);
        }
        if (r.nextInt(4) == 0) {
            var key = ControlKeys.values()[r.nextInt(ControlKeys.values().length)];
            if (r.nextBoolean()) key = ControlKeys.values()[22 + r.nextInt(4)];
            boolean pressed = r.nextInt(3) > 0;
            var keyboard = input.getKeyBoardInputProcesseor();
            var states = (boolean[]) get(keyboard, keyboard.getClass(), "keystate");
            var modified = (long[]) get(keyboard, keyboard.getClass(), "keytime");
            if (states[key.keycode] != pressed) {
                states[key.keycode] = pressed;
                modified[key.keycode] = 1;
            }
            g.line("control", key.id, pressed);
        }
    }

    private static void practice(Golden g, Mode mode) throws Exception {
        var r = g.random;
        var chart = SampleChart.playable(r, mode, 8, 0.05);
        chart.write(g);
        var model = chart.decode();
        var config = new Config();
        config.setScrollDutationLow(50 + r.nextInt(300));
        config.setScrollDutationHigh(20 + r.nextInt(100));
        config.setAnalogTicksPerScroll(1 + r.nextInt(5));
        var practice = new PracticeConfiguration();
        practice.create(model, config);
        int visible = 1 + r.nextInt(14);
        practice.setVisibleItemCount(visible);
        g.line("practice", config.getScrollDurationLow(), config.getScrollDurationHigh(), config.getAnalogTicksPerScroll(),
                visible, "=", describe(practice));
        var input = input(mode);
        Object controls = get(practice, PracticeConfiguration.class, "controls");
        for (int step = 0; step < 100; step++) {
            int delay = DELAYS[r.nextInt(DELAYS.length)];
            change(g, input, mode, delay, null);
            age(controls, "nextHoldTick", delay);
            switch (r.nextInt(20)) {
                case 0 -> {
                    int item = r.nextInt(12);
                    practice.selectVisibleItem(item);
                    g.line("select", item);
                }
                case 1 -> {
                    int item = r.nextInt(12);
                    boolean increment = r.nextBoolean();
                    practice.changeVisibleItem(item, increment);
                    g.line("change", item, increment);
                }
                case 2 -> {
                    float position = r.nextInt(120) / 100f - 0.1f;
                    practice.setItemScrollPosition(position);
                    g.line("scroll", position);
                }
                default -> { }
            }
            practice.processInput(input);
            g.line("process", delay, "=", describe(practice));
        }
    }

    private static String describe(PracticeConfiguration practice) {
        var property = practice.getPracticeProperty();
        var text = new StringBuilder();
        for (int i = 0; i < 13; i++) {
            if (!practice.isVisibleItemAvailable(i)) break;
            text.append(practice.getVisibleItemText(i).replace(' ', '_')).append(practice.isVisibleItemSelected(i) ? "*;" : ";");
        }
        for (var value : new Object[] {practice.getItemScrollPosition(), property.starttime, property.endtime, property.gaugecategory,
                property.gaugetype, property.startgauge, property.random, property.random2, property.doubleop, property.judgerank,
                property.freq, property.total, property.graphtype})
            text.append(value).append(',');
        return ChartDump.hash(text.toString());
    }

    private static void controls(Golden g, Mode mode, int run) throws Exception {
        var r = g.random;
        var chart = SampleChart.playable(r, mode, 2, 0.1);
        chart.write(g);
        var model = chart.decode();
        var settings = new PlayerConfig();
        settings.setWindowHold(r.nextInt(4) == 0);
        settings.setExitPressDuration(300 + r.nextInt(600));
        var saved = settings.getPlayConfig(mode).getPlayconfig();
        saved.setAnalogScratchHispeed(r.nextBoolean());
        saved.setHispeed(2);
        saved.setFixhispeed(r.nextInt(5));
        saved.setHispeedAutoAdjust(r.nextInt(3) == 0);
        saved.setEnablelanecover(r.nextInt(3) == 0);
        saved.setEnablelift(r.nextInt(3) > 0);
        saved.setEnablehidden(r.nextInt(3) > 0);
        saved.setLanecovermarginlow(r.nextInt(20) / 1000f);
        saved.setLanecovermarginhigh(r.nextInt(50) / 1000f);
        saved.setLanecoverswitchduration(r.nextInt(500));
        var playing = saved.clone();
        var input = input(mode);
        var main = allocate(MainController.class);
        set(main, MainController.class, "input", input);
        set(main, MainController.class, "player", settings);
        var resource = allocate(PlayerResource.class);
        set(resource, PlayerResource.class, "pconfig", settings);
        var player = allocate(Player.class);
        var timer = new TimerManager();
        timer.setMainState(null);
        set(player, MainState.class, "main", main);
        set(player, MainState.class, "resource", resource);
        set(player, MainState.class, "timer", timer);
        set(player, BMSPlayer.class, "model", model);
        var renderer = allocate(LaneRenderer.class);
        set(renderer, LaneRenderer.class, "main", player);
        set(renderer, LaneRenderer.class, "config", settings);
        set(renderer, LaneRenderer.class, "playconfig", playing);
        renderer.init(model);
        double bpm = r.nextInt(3) == 0 ? 0 : 60 + r.nextInt(200);
        set(renderer, LaneRenderer.class, "nowbpm", bpm);
        player.lanes = renderer;
        boolean automatic = run % 6 == 5;
        var controls = new ControlInputProcessor(player, automatic ? BMSPlayerMode.AUTOPLAY : BMSPlayerMode.PLAY);
        g.line("controls", automatic, settings.isWindowHold(), settings.getExitPressDuration(), saved.isAnalogScratchHispeed(),
                saved.getFixhispeed(), saved.isEnableHispeedAutoAdjust(), saved.isEnablelanecover(), saved.isEnablelift(),
                saved.isEnablehidden(), saved.getLanecovermarginlow(), saved.getLanecovermarginhigh(),
                saved.getLanecoverswitchduration(), bpm);
        for (int step = 0; step < 100; step++) {
            int delay = DELAYS[r.nextInt(DELAYS.length)];
            change(g, input, mode, delay, null);
            for (String name : new String[] {"startpressedtime", "lanecovertiming", "laneCoverStartTiming", "exitpressedtime"})
                age(controls, name, delay);
            if (r.nextInt(5) == 0) {
                int button = r.nextInt(6);
                boolean pressed = r.nextInt(3) > 0;
                switch (button) {
                    case 0, 1 -> input.startChanged(pressed);
                    case 2 -> input.startChanged(r.nextInt(2), pressed);
                    case 3, 4 -> input.setSelectPressed(pressed);
                    default -> input.setSelectPressed(1, pressed);
                }
                if (button == 2) {
                    // The side is random, so set both
                    input.startChanged(0, pressed);
                    input.startChanged(1, pressed);
                }
                g.line("button", button, pressed);
            }
            if (r.nextInt(20) == 0) {
                float scroll = r.nextInt(7) - 3;
                input.addScroll(0, scroll);
                g.line("wheel", scroll);
            }
            if (r.nextInt(10) == 0) {
                boolean enabled = r.nextInt(4) > 0;
                controls.setEnableControl(enabled);
                controls.setEnableCursor(r.nextInt(100) > -1 && enabled);
                g.line("enable", enabled);
            }
            boolean started = r.nextInt(3) > 0;
            if (started) timer.setTimerOn(SkinProperty.TIMER_PLAY); else timer.setTimerOff(SkinProperty.TIMER_PLAY);
            player.noteEnd = r.nextInt(30) == 0;
            player.stopped = false;
            player.speed = 0;
            controls.input();
            g.line("input", delay, started, player.noteEnd, "=", player.stopped, player.speed, playing.getHispeed(),
                    playing.getDuration(), playing.getLanecover(), playing.getLift(), playing.getHidden(),
                    playing.isEnablelanecover(), input.startPressed(), input.isSelectPressed());
        }
    }

    private static Object[] scratches(int threshold) throws Exception {
        var type = bms.player.beatoraja.input.controller.BMControllerInputProcessor.class;
        var algorithms = new Object[2];
        for (int i = 0; i < 2; i++) {
            var constructor = Class.forName(type.getName() + "$AnalogScratchAlgorithmVersion" + (i + 1)).getDeclaredConstructor(int.class);
            constructor.setAccessible(true);
            algorithms[i] = constructor.newInstance(threshold);
        }
        return algorithms;
    }

    /** A turntable that turns, stops and turns back. */
    private static void scratch(Golden g, int run) throws Exception {
        var r = g.random;
        int threshold = 1 + r.nextInt(20);
        g.line("scratch", threshold);
        var algorithms = scratches(threshold);
        float position = r.nextInt(200) / 100f - 1;
        int speed = 0;
        for (int step = 0; step < 400; step++) {
            if (r.nextInt(12) == 0) speed = r.nextInt(3) == 0 ? 0 : r.nextInt(17) - 8;
            float old = position;
            position += speed * (run % 3 == 0 ? 0.05f : 0.005f);
            if (position > 1) position -= 2;
            if (position < -1) position += 2;
            if (r.nextInt(100) == 0) {
                for (var algorithm : algorithms) call(algorithm, "reset", new Class<?>[] {float.class}, position);
                g.line("scratch_reset", position);
            }
            boolean plus = r.nextBoolean();
            var results = new Object[2];
            for (int i = 0; i < 2; i++)
                results[i] = call(algorithms[i], "analogScratchInput", new Class<?>[] {float.class, boolean.class}, position, plus);
            g.line("turn", position, plus, old, "=", results[0], results[1],
                    bms.player.beatoraja.input.controller.BMControllerInputProcessor.computeAnalogDiff(old, position));
        }
    }

    private static Object call(Object target, String name, Class<?>[] types, Object... arguments) throws Exception {
        var method = target.getClass().getDeclaredMethod(name, types);
        method.setAccessible(true);
        return method.invoke(target, arguments);
    }

    /** The timers of the measure lines, key beams and characters. */
    private static void timers(Golden g, Mode mode) throws Exception {
        var r = g.random;
        var chart = SampleChart.playable(r, mode, 4, 0.1);
        chart.write(g);
        var model = chart.decode();
        var player = allocate(Player.class);
        var timer = new TimerManager();
        timer.setMainState(null);
        var main = allocate(MainController.class);
        var input = input(mode);
        var offsets = new bms.player.beatoraja.skin.SkinObject.SkinOffset[SkinProperty.OFFSET_MAX + 1];
        java.util.Arrays.setAll(offsets, i -> new bms.player.beatoraja.skin.SkinObject.SkinOffset());
        set(main, MainController.class, "offset", offsets);
        set(main, MainController.class, "input", input);
        var resource = allocate(PlayerResource.class);
        boolean automatic = r.nextInt(4) == 0;
        set(resource, PlayerResource.class, "mode", automatic ? BMSPlayerMode.AUTOPLAY : BMSPlayerMode.PLAY);
        set(player, MainState.class, "main", main);
        set(player, MainState.class, "timer", timer);
        set(player, MainState.class, "resource", resource);
        var judge = allocate(JudgeManager.class);
        long[] pressed = new long[BMSPlayerInputProcessor.KEYSTATE_SIZE];
        java.util.Arrays.fill(pressed, Long.MIN_VALUE);
        set(judge, AbstractJudgeManager.class, "auto_presstime", pressed);
        player.judge = judge;
        int speed = new int[] {100, 50, 200}[r.nextInt(3)], freq = new int[] {100, 100, 80, 150}[r.nextInt(4)];
        set(player, BMSPlayer.class, "playspeed", speed);
        boolean quarters = r.nextInt(4) > 0;
        var rhythm = new RhythmTimerProcessor(model, quarters);
        var property = new LaneProperty(mode);
        var beams = new KeyInputProccessor(player, property);
        g.line("timers", automatic, quarters, "=", (long[]) get(rhythm, RhythmTimerProcessor.class, "quarterNoteTimes"));
        long now = 1_000_000 + r.nextInt(1000);
        for (int step = 0; step < 80; step++) {
            long delta = r.nextInt(120_000);
            now += delta;
            set(timer, TimerManager.class, "nowmicrotime", now);
            if (step == 3) timer.setTimerOn(SkinProperty.TIMER_PLAY);
            int key = r.nextInt(mode.key + 2 * mode.player);
            boolean down = r.nextInt(3) == 0;
            if (r.nextInt(5) == 0) pressed[key] = down ? now : Long.MIN_VALUE; else input.setKeyState(key, down, now);
            g.line("press", key, down, pressed[key] != Long.MIN_VALUE, input.getKeyState(key));
            boolean started = r.nextInt(5) > 0;
            set(beams, KeyInputProccessor.class, "isJudgeStarted", started);
            set(beams, KeyInputProccessor.class, "keyBeamStop", step > 70);
            if (r.nextInt(4) == 0) {
                int lane = r.nextInt(mode.key);
                beams.inputKeyOn(lane);
                g.line("beam", lane, now, step > 70);
            }
            double bpm = 60 + r.nextInt(200);
            rhythm.update(player, delta, bpm, freq);
            beams.input();
            var text = new StringBuilder();
            for (int id = 0; id < SkinProperty.TIMER_MAX; id++)
                if (timer.isTimerOn(id) && id != SkinProperty.TIMER_PLAY) text.append(id).append(':').append(timer.getMicroTimer(id)).append(',');
            g.line("time", now, delta, step >= 3, started, step > 70, bpm, speed, freq, "=", rhythm.getNowQuarterNoteTime(),
                    (int) offsets[SkinProperty.OFFSET_SCRATCHANGLE_1P].r, (int) offsets[SkinProperty.OFFSET_SCRATCHANGLE_2P].r, text);
        }
    }
}
