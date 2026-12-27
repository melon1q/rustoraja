package bms.player.beatoraja.play;

import static bms.player.beatoraja.input.KeyboardQueueTestSupport.allocate;
import static bms.player.beatoraja.input.KeyboardQueueTestSupport.set;

import java.util.Arrays;

import bms.model.*;
import bms.player.beatoraja.*;
import bms.player.beatoraja.play.JudgeProperty.JudgeWindow;
import bms.player.beatoraja.play.SkinNote.SkinLane;
import bms.player.beatoraja.skin.*;
import bms.player.beatoraja.skin.SkinObject.SkinOffset;
import com.badlogic.gdx.graphics.Color;
import com.badlogic.gdx.graphics.g2d.SpriteBatch;
import com.badlogic.gdx.graphics.g2d.TextureRegion;
import com.badlogic.gdx.graphics.glutils.ShaderProgram;
import com.badlogic.gdx.math.Rectangle;

/** What LaneRenderer draws, through a sprite batch that writes the calls down. */
public final class LaneGolden {
    static final class Player extends BMSPlayer {
        AbstractJudgeManager judge;
        boolean practice, noteEnd, stopped;
        int speed;
        long quarter;
        LaneRenderer lanes;
        PracticeConfiguration practiceConfiguration;
        private Player() { super(null, null); }
        @Override public int getState() { return practice ? STATE_PRACTICE : STATE_PLAY; }
        @Override public long getNowQuarterNoteTime() { return quarter; }
        @Override public AbstractJudgeManager getJudgeManager() { return judge; }
        @Override public PracticeConfiguration getPracticeConfiguration() { return practiceConfiguration; }
        @Override public LaneRenderer getLanerender(int player) { return player == 0 ? lanes : null; }
        @Override public boolean isNoteEnd() { return noteEnd; }
        @Override public void stopPlay() { stopped = true; }
        @Override public void setPlaySpeed(int value) { speed = value; }
    }

    private static final class Batch extends SpriteBatch {
        TextureRegion[] images;
        StringBuilder text;
        Color color;
        int draws;
        @Override public Color getColor() { return color; }
        @Override public void setColor(Color value) { color.set(value); }
        @Override public void setColor(float r, float g, float b, float a) { color.set(r, g, b, a); }
        @Override public void setShader(ShaderProgram shader) { }
        @Override public void setBlendFunction(int src, int dst) { }
        @Override public void flush() { }
        @Override public void draw(TextureRegion image, float x, float y, float w, float h) {
            int index = Arrays.asList(images).indexOf(image);
            // The images of the lines are copies, which only differ in their width
            if (index < 0) index = LINES + (int) w - 1;
            text.append(index);
            for (float value : index < LINES ? new float[] {x, y, w, h, index < JUDGE ? color.a : color.r} : new float[] {y})
                text.append(' ').append(String.format("%08x", Float.floatToIntBits(value)));
            text.append('\n');
            draws++;
        }
        @Override public void draw(TextureRegion image, float x, float y, float ox, float oy,
                float w, float h, float sx, float sy, float rotation) {
            draw(image, x, y, w, h);
        }
    }

    private static final int JUDGE = 14, LINES = 15;

    public static void write(Golden g) {
        try (var gl = new MockTextureEnvironment()) {
            var texture = gl.createTexture();
            Mode[] modes = {Mode.BEAT_7K, Mode.POPN_9K, Mode.BEAT_5K, Mode.BEAT_14K, Mode.KEYBOARD_24K};
            for (int run = 0; run < 45; run++) {
                var mode = modes[run % modes.length];
                var chart = SampleChart.playable(g.random, mode, 3, 0.05 + g.random.nextDouble() * 0.2);
                chart.write(g);
                run(g, chart.decode(), new TextureRegion(texture));
            }
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static <T> T instance(Class<T> type, Object... fields) throws Exception {
        T value = allocate(type);
        for (int i = 0; i < fields.length; i += 2) set(value, type, (String) fields[i], fields[i + 1]);
        return value;
    }

    private static float unit(Golden g) {
        return g.random.nextInt(4) == 0 ? g.random.nextInt(2) : g.random.nextInt(1000) / 1000f;
    }

    private static void run(Golden g, BMSModel model, TextureRegion image) throws Exception {
        var r = g.random;
        var images = new TextureRegion[LINES];
        Arrays.setAll(images, i -> new TextureRegion(image));
        var lines = new SkinImage[4];
        for (int i = 0; i < lines.length; i++) {
            lines[i] = new SkinImage(new TextureRegion(image));
            SkinObjectOffsetCenterTest.destination(lines[i], 0, 0, 0, i + 1, 1, 0, 0);
        }
        int count = model.getMode().key;
        boolean falls = r.nextInt(3) == 0;
        float laneY = r.nextInt(300), laneHeight = 200 + r.nextInt(600) + r.nextFloat(), scale = 4 + r.nextInt(20);
        int fallY = r.nextInt(200) - 150;
        var lanes = new SkinLane[count];
        for (int i = 0; i < count; i++) {
            lanes[i] = allocate(SkinLane.class);
            lanes[i].region = new Rectangle(50 + i * 31.5f, laneY, 30, laneHeight);
            lanes[i].scale = scale + i % 2;
            lanes[i].dstnote2 = falls ? fallY : Integer.MIN_VALUE;
            lanes[i].noteImage = images[0];
            lanes[i].processedImage = images[1];
            lanes[i].mineImage = images[2];
            lanes[i].hiddenImage = images[3];
            lanes[i].longImage = Arrays.copyOfRange(images, 4, 14);
        }
        g.line("lanes", laneY, laneHeight, scale, falls ? fallY : "null");
        var header = new SkinHeader();
        header.setSourceResolution(Resolution.HD);
        header.setDestinationResolution(Resolution.HD);
        var skin = new PlaySkin(header);
        skin.setLaneGroupRegion(new Rectangle[0]);
        skin.setLaneRegion(new Rectangle[] {lanes[0].region});
        skin.setLine(new SkinImage[] {lines[0]});
        skin.setTimeLine(new SkinImage[] {lines[1]});
        skin.setBPMLine(new SkinImage[] {lines[2]});
        skin.setStopLine(new SkinImage[] {lines[3]});

        var config = new PlayerConfig();
        config.setJudgetiming(0);
        var play = new PlayConfig();
        play.setFixhispeed(r.nextInt(5));
        play.setHispeed(0.5f + r.nextInt(100) / 16f);
        play.setDuration(100 + r.nextInt(1000));
        play.setHispeedMargin(0.25f);
        var offsets = new SkinOffset[SkinProperty.OFFSET_MAX + 1];
        Arrays.setAll(offsets, i -> new SkinOffset());
        var timer = new TimerManager();
        var player = instance(Player.class);
        set(player, MainState.class, "main", instance(MainController.class, "offset", offsets));
        set(player, MainState.class, "timer", timer);
        set(player, MainState.class, "skin", skin);
        var judge = allocate(JudgeManager.class);
        var property = new LaneProperty(model.getMode());
        var states = judge.initLanes(property, new Lane[count]);
        set(judge, AbstractJudgeManager.class, "states", states);
        var rule = model.getMode() == Mode.POPN_9K ? JudgeProperty.PMS : JudgeProperty.SEVENKEYS;
        set(judge, AbstractJudgeManager.class, "window", new JudgeWindow(rule, 100, new int[] {100, 100, 100}));
        player.judge = judge;
        player.practiceConfiguration = new PracticeConfiguration();
        var renderer = instance(LaneRenderer.class, "main", player, "config", config, "playconfig", play);
        player.lanes = renderer;
        renderer.init(model);
        g.line("init", play.getFixhispeed(), play.getDuration(), play.getHispeed(), "=", renderer.getMainBPM(),
                renderer.getMinBPM(), renderer.getMaxBPM());
        Class<?> overlay = Class.forName(LaneRenderer.class.getName() + "$JudgeAreaOverlay");
        Object judgeArea = allocate(overlay);
        set(judgeArea, overlay, "this$0", renderer);
        String[] colors = {"0000ff20", "00ff0020", "ffff0020", "ff800020", "ff000020"};
        set(judgeArea, overlay, "color", Arrays.stream(colors).map(Color::valueOf).toArray(Color[]::new));
        set(judgeArea, overlay, "white", images[JUDGE]);

        var timelines = model.getAllTimeLines();
        int last = (int) timelines[timelines.length - 1].getTime();
        int judged = 0;
        for (int time = r.nextInt(200) - 100; time < last + 500; time += r.nextInt(500)) {
            // The notes that have passed are judged, or missed
            for (; judged < timelines.length && timelines[judged].getTime() < time + r.nextInt(100); judged++) {
                int[] judges = new int[count];
                for (int lane = 0; lane < count; lane++) {
                    var note = timelines[judged].getNote(lane);
                    if (note == null) continue;
                    judges[lane] = r.nextInt(3) == 0 ? r.nextInt(6) : 1;
                    note.setState(judges[lane]);
                    states[lane].processing = null;
                    if (note instanceof LongNote ln && !ln.isEnd()) {
                        if (r.nextInt(3) > 0) states[lane].processing = ln.getPair();
                        set(states[lane], states[lane].getClass(), "passing", ln);
                        set(states[lane], states[lane].getClass(), "inclease", r.nextBoolean());
                    }
                }
                g.line("judge", judged, judges);
            }
            var held = new StringBuilder();
            for (var state : states) {
                held.append(state.processing != null ? 'p' : '-');
                held.append(judge.getHellChargeJudge(state.lane) ? 'h' : '-');
            }
            g.line("held", held);
            if (r.nextInt(4) == 0) {
                play.setLanecover(unit(g));
                play.setLift(unit(g) / 2);
                play.setHidden(unit(g));
                play.setEnablelanecover(r.nextBoolean());
                play.setEnablelift(r.nextBoolean());
                play.setEnablehidden(r.nextBoolean());
                play.setEnableConstant(r.nextInt(3) == 0);
                play.setConstantFadeinTime(r.nextInt(400) - 200);
                config.setBpmguide(r.nextBoolean());
                config.setShowjudgearea(r.nextInt(3) == 0);
                set(renderer, LaneRenderer.class, "judgearea", config.isShowjudgearea() ? judgeArea : null);
                config.setMarkprocessednote(r.nextBoolean());
                config.setShowhiddennote(r.nextBoolean());
                config.setShowpastnote(r.nextBoolean());
                g.line("config", play.getLanecover(), play.getLift(), play.getHidden(), play.isEnablelanecover(), play.isEnablelift(),
                        play.isEnablehidden(), play.isEnableConstant(), play.getConstantFadeinTime(), config.isBpmguide(),
                        config.isShowjudgearea(), config.isMarkprocessednote(), config.isShowhiddennote(), config.isShowpastnote());
            }
            var offset = new SkinOffset();
            if (r.nextInt(3) == 0) {
                offset.x = r.nextInt(9) - 4;
                offset.y = r.nextInt(9) - 4;
                offset.w = r.nextInt(21) - 10;
                offset.h = r.nextInt(21) - 4;
            }
            int center = r.nextInt(10), beat = r.nextInt(200);
            int[] expansion = r.nextInt(3) == 0 ? new int[] {100 + r.nextInt(100), 100 + r.nextInt(100)} : new int[] {100, 100};
            skin.setNoteExpansionRate(expansion);
            set(timer, TimerManager.class, "nowmicrotime", 1_000_000L);
            player.quarter = 1000 - beat;
            timer.setTimerOff(SkinProperty.TIMER_PLAY);
            player.practice = r.nextInt(12) == 0;
            player.practiceConfiguration.getPracticeProperty().starttime = time;
            // The renderer subtracts the start of the play timer
            timer.setMicroTimer(SkinProperty.TIMER_PLAY, 0);
            var batch = instance(Batch.class, "images", images, "text", new StringBuilder(), "color", new Color(Color.WHITE));
            var sprite = SkinObjectOffsetCenterTest.renderer(null);
            set(sprite, Skin.SkinObjectRenderer.class, "sprite", batch);
            renderer.drawLane(sprite, time, lanes, new SkinOffset[] {offset}, center);
            var hidden = offsets[SkinProperty.OFFSET_HIDDEN_COVER];
            g.line("draw", time, player.practice, new float[] {offset.x, offset.y, offset.w, offset.h}, center, beat, expansion,
                    "=", batch.draws, ChartDump.hash(batch.text.toString()), renderer.getNowBPM(), renderer.getCurrentDuration(),
                    offsets[SkinProperty.OFFSET_LIFT].y, offsets[SkinProperty.OFFSET_LANECOVER].y,
                    play.isEnablehidden() ? hidden.y : -1f);
        }
    }
}
