package bms.player.beatoraja;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Random;

import bms.player.beatoraja.audio.AudioGolden;
import bms.player.beatoraja.audio.EffectGolden;
import bms.player.beatoraja.audio.PcmGolden;
import bms.player.beatoraja.graphics.PixmapGolden;
import bms.player.beatoraja.input.controller.ControllerGolden;
import bms.player.beatoraja.input.mouse.MouseGolden;
import bms.player.beatoraja.ir.IRDataGolden;
import bms.player.beatoraja.ir.IRGolden;
import bms.player.beatoraja.pattern.PatternModifyLog;
import bms.player.beatoraja.input.keyboard.TablesGolden;
import bms.player.beatoraja.pattern.PatternGolden;
import bms.player.beatoraja.play.AngolmoisGolden;
import bms.player.beatoraja.play.JudgeGolden;
import bms.player.beatoraja.play.JudgeRunGolden;
import bms.player.beatoraja.play.ScoresGolden;
import bms.player.beatoraja.play.KeyPressGolden;
import bms.player.beatoraja.play.LaneGolden;
import bms.player.beatoraja.play.PlayGolden;
import bms.player.beatoraja.play.PlayInputGolden;
import bms.player.beatoraja.play.RulesGolden;
import bms.player.beatoraja.preview.PreviewFixturesGolden;
import bms.player.beatoraja.preview.PreviewGolden;
import bms.player.beatoraja.select.BarGolden;
import bms.player.beatoraja.select.SelectGolden;
import bms.player.beatoraja.skin.SkinGolden;
import bms.player.beatoraja.skin.SkinLoadGolden;
import bms.player.beatoraja.song.SongFilesGolden;
import bms.player.beatoraja.song.SongDatabaseGolden;
import bms.player.beatoraja.song.SongGolden;

/**
 * Records what the original Java classes return, one call per line: "name argument... = result...".
 * Floating point values are written as raw bits. rust/tests/golden_parity.rs replays the lines.
 */
public final class Golden {
    private final StringBuilder out = new StringBuilder();
    public final Random random = new Random(20240229);

    /** What was recorded so far */
    public String text() {
        return out.toString();
    }

    /** Appends one line. "=" separates the arguments from the results. */
    public void line(Object... values) {
        for (int i = 0; i < values.length; i++) {
            if (i > 0) out.append(' ');
            append(values[i]);
        }
        out.append('\n');
    }

    /** Appends lines as they are */
    public void raw(String lines) {
        out.append(lines);
    }

    private void append(Object value) {
        if (value instanceof Float f) out.append(String.format("%08x", Float.floatToRawIntBits(f)));
        else if (value instanceof Double d) out.append(String.format("%016x", Double.doubleToRawLongBits(d)));
        else if (value instanceof Boolean b) out.append(b ? 1 : 0);
        else if (value instanceof String s) out.append(s.isEmpty() ? "\"\"" : s.replace(' ', '_'));
        else if (value instanceof int[] a) join(a.length, i -> a[i]);
        else if (value instanceof float[] a) join(a.length, i -> a[i]);
        else if (value instanceof long[] a) join(a.length, i -> a[i]);
        else if (value instanceof double[] a) join(a.length, i -> a[i]);
        else if (value instanceof boolean[] a) join(a.length, i -> a[i]);
        else out.append(value);
    }

    private void join(int length, java.util.function.IntFunction<Object> element) {
        if (length == 0) out.append('-');
        for (int i = 0; i < length; i++) {
            if (i > 0) out.append(',');
            append(element.apply(i));
        }
    }

    /** The files to write, or all of them if empty */
    private static java.util.List<String> only;

    public static void main(String[] args) throws IOException {
        Path directory = Path.of(args[0]);
        // Charts with warnings are intended
        if (!Boolean.getBoolean("log")) java.util.logging.Logger.getGlobal().setLevel(java.util.logging.Level.OFF);
        only = java.util.List.of(args).subList(1, args.length);
        write(directory, "chart", ChartGolden::write);
        write(directory, "ir_data", IRDataGolden::write);
        write(directory, "select", SelectGolden::write);
        write(directory, "bars", BarGolden::write);
        write(directory, "data", DataGolden::write);
        write(directory, "judge_run", JudgeRunGolden::write);
        write(directory, "database", DatabaseGolden::write);
        write(directory, "scores", ScoresGolden::write);
        write(directory, "pattern", PatternGolden::write);
        write(directory, "tables", TablesGolden::write);
        write(directory, "enums", Golden::enums);
        write(directory, "audio", AudioGolden::write);
        write(directory, "effects", EffectGolden::write);
        write(directory, "pcm", PcmGolden::write);
        write(directory, "controller", ControllerGolden::write);
        write(directory, "mouse", MouseGolden::write);
        write(directory, "ir", IRGolden::write);
        write(directory, "play", PlayGolden::write);
        write(directory, "lanes", LaneGolden::write);
        write(directory, "play_input", PlayInputGolden::write);
        write(directory, "judge", JudgeGolden::write);
        write(directory, "angolmois", AngolmoisGolden::write);
        write(directory, "key_press", KeyPressGolden::write);
        write(directory, "rules", RulesGolden::write);
        write(directory, "preview", PreviewGolden::write);
        write(directory, "preview_fixtures", g -> g.raw(PreviewFixturesGolden.text()));
        write(directory, "pixmap", PixmapGolden::write);
        write(directory, "skin", SkinGolden::write);
        write(directory, "skin_load", SkinLoadGolden::write);
        write(directory, "song", SongGolden::write);
        write(directory, "song_database", SongDatabaseGolden::write);
        write(directory, "song_files", SongFilesGolden::write);
    }

    private static void write(Path directory, String name, java.util.function.Consumer<Golden> source) throws IOException {
        if (!only.isEmpty() && !only.contains(name)) return;
        var golden = new Golden();
        source.accept(golden);
        Files.writeString(directory.resolve(name + ".txt"), golden.out);
    }

    private static void enums(Golden g) {
        for (Resolution r : Resolution.values())
            g.line("resolution", r.ordinal(), "=", r.name(), r.width, r.height, r.toString());
        for (ClearType c : ClearType.values()) g.line("clear", c.ordinal(), "=", c.name(), c.id, c.gaugetype);
        for (int i = -2; i <= 13; i++) {
            var gauge = ClearType.getClearTypeByGauge(i);
            g.line("clear_by_id", i, "=", ClearType.getClearTypeByID(i).name());
            g.line("clear_by_gauge", i, "=", gauge == null ? "null" : gauge.name());
            var replay = BMSPlayerMode.getReplayMode(i);
            g.line("replay_mode", i, "=", replay == null ? "null" : replay.mode.name() + ":" + replay.id);
        }
        for (double section : new double[] {-1, -0.0, 0, 3.5, Double.NaN, Double.POSITIVE_INFINITY, -Double.MIN_VALUE})
            for (boolean modify : new boolean[] {false, true})
                g.line("pattern_valid", section, modify, "=", new PatternModifyLog(section, modify ? new int[] {1} : null).validate());
        g.line("pattern_default", "=", new PatternModifyLog().section, new PatternModifyLog().validate());
        g.line("player_information", "=", new PlayerInformation().getSyncRevision());
        // removeInvalidElements on both overloads; "x" is null
        for (int i = 0; i < 40; i++) {
            var logs = new PatternModifyLog[g.random.nextInt(7)];
            var sections = new StringBuilder("[");
            for (int j = 0; j < logs.length; j++) {
                int section = g.random.nextInt(9) - 4;
                if (section != -4) logs[j] = new PatternModifyLog(section, new int[0]);
                sections.append(section == -4 ? "x" : section).append(';');
            }
            var list = new java.util.ArrayList<>(java.util.Arrays.asList(logs));
            g.line("remove_invalid", sections, "=", sections(java.util.Arrays.asList(Validatable.removeInvalidElements(logs))),
                    sections(Validatable.removeInvalidElements(list)));
        }
        playerData(g);
    }

    /** The counters in declaration order, all valid except the one that is changed. */
    private static void playerData(Golden g) {
        for (int changed = -1; changed < 17; changed++) {
            for (long value : changed < 0 ? new long[] {0} : new long[] {-1, 0, 1, Long.MIN_VALUE, Long.MAX_VALUE}) {
                long[] v = new long[17];
                for (int i = 0; i < v.length; i++) v[i] = i == changed ? value : 100 + g.random.nextInt(1000);
                if (changed != 1 && changed != 2) v[1] = v[2] + g.random.nextInt(3);
                var data = new PlayerData();
                data.setDate(v[0]); data.setPlaycount(v[1]); data.setClear(v[2]);
                data.setEpg(v[3]); data.setLpg(v[4]); data.setEgr(v[5]); data.setLgr(v[6]);
                data.setEgd(v[7]); data.setLgd(v[8]); data.setEbd(v[9]); data.setLbd(v[10]);
                data.setEpr(v[11]); data.setLpr(v[12]); data.setEms(v[13]); data.setLms(v[14]);
                data.setPlaytime(v[15]); data.setMaxcombo(v[16]);
                long[] counts = new long[24];
                for (int judge = -1; judge < 7; judge++) {
                    counts[(judge + 1) * 3] = data.getJudgeCount(judge);
                    counts[(judge + 1) * 3 + 1] = data.getJudgeCount(judge, true);
                    counts[(judge + 1) * 3 + 2] = data.getJudgeCount(judge, false);
                }
                g.line("player_data", v, "=", data.validate(), counts);
            }
        }
    }

    private static String sections(java.util.List<PatternModifyLog> logs) {
        var result = new StringBuilder("[");
        for (var log : logs) result.append((int) log.section).append(';');
        return result.toString();
    }
}
