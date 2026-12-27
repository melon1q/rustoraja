package bms.player.beatoraja;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Random;

import bms.player.beatoraja.audio.AudioGolden;
import bms.player.beatoraja.input.mouse.MouseGolden;
import bms.player.beatoraja.ir.IRGolden;
import bms.player.beatoraja.pattern.PatternModifyLog;
import bms.player.beatoraja.play.PlayGolden;
import bms.player.beatoraja.preview.PreviewGolden;
import bms.player.beatoraja.skin.SkinGolden;
import bms.player.beatoraja.song.SongGolden;

/**
 * Records what the original Java classes return, one call per line: "name argument... = result...".
 * Floating point values are written as raw bits. rust/tests/golden_parity.rs replays the lines.
 */
public final class Golden {
    private final StringBuilder out = new StringBuilder();
    public final Random random = new Random(20240229);

    /** Appends one line. "=" separates the arguments from the results. */
    public void line(Object... values) {
        for (int i = 0; i < values.length; i++) {
            if (i > 0) out.append(' ');
            append(values[i]);
        }
        out.append('\n');
    }

    private void append(Object value) {
        if (value instanceof Float f) out.append(String.format("%08x", Float.floatToRawIntBits(f)));
        else if (value instanceof Double d) out.append(String.format("%016x", Double.doubleToRawLongBits(d)));
        else if (value instanceof Boolean b) out.append(b ? 1 : 0);
        else if (value instanceof String s) out.append(s.isEmpty() ? "\"\"" : s.replace(' ', '_'));
        else if (value instanceof int[] a) join(a.length, i -> a[i]);
        else if (value instanceof float[] a) join(a.length, i -> a[i]);
        else out.append(value);
    }

    private void join(int length, java.util.function.IntFunction<Object> element) {
        if (length == 0) out.append('-');
        for (int i = 0; i < length; i++) {
            if (i > 0) out.append(',');
            append(element.apply(i));
        }
    }

    public static void main(String[] args) throws IOException {
        Path directory = Path.of(args[0]);
        write(directory, "enums", Golden::enums);
        write(directory, "audio", AudioGolden::write);
        write(directory, "mouse", MouseGolden::write);
        write(directory, "ir", IRGolden::write);
        write(directory, "play", PlayGolden::write);
        write(directory, "preview", PreviewGolden::write);
        write(directory, "skin", SkinGolden::write);
        write(directory, "song", SongGolden::write);
    }

    private static void write(Path directory, String name, java.util.function.Consumer<Golden> source) throws IOException {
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
    }

    private static String sections(java.util.List<PatternModifyLog> logs) {
        var result = new StringBuilder("[");
        for (var log : logs) result.append((int) log.section).append(';');
        return result.toString();
    }
}
