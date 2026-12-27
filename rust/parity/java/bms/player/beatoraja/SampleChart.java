package bms.player.beatoraja;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.charset.StandardCharsets;
import java.util.Base64;
import java.util.Random;
import java.util.zip.GZIPOutputStream;

import bms.model.BMSDecoder;
import bms.model.BMSModel;
import bms.model.BMSONDecoder;
import bms.model.ByteArrayChartSource;
import bms.model.ChartInformation;
import bms.model.Mode;

/** A chart that is written to a golden file, so that both sides decode the same one. */
public record SampleChart(boolean bmson, String location, byte[] data, int lntype, int[] randoms) {
    /** A new model at each call. */
    public BMSModel decode() {
        var info = new ChartInformation(new ByteArrayChartSource(location, data), lntype, randoms);
        return (bmson ? new BMSONDecoder(0) : new BMSDecoder(0)).decode(info);
    }

    /** The state line "chart". */
    public void write(Golden g) {
        var packed = new ByteArrayOutputStream();
        try (var gzip = new GZIPOutputStream(packed)) {
            gzip.write(data);
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
        g.line("chart", bmson, location, lntype, randoms == null ? "null" : randoms,
                Base64.getUrlEncoder().withoutPadding().encodeToString(packed.toByteArray()));
    }

    /** One of the charts that try out the parser. Its model has at least one timeline. */
    public static SampleChart odd(Random r) {
        while (true) {
            var chart = r.nextInt(3) == 0
                    ? new SampleChart(true, "a.bmson", ChartGolden.bmson(r), r.nextInt(3), null)
                    : bms(r, r.nextInt(6) == 0);
            var model = chart.decode();
            if (model != null && model.getAllTimeLines().length > 0) return chart;
        }
    }

    private static SampleChart bms(Random r, boolean pms) {
        return new SampleChart(false, pms ? "a.pms" : "a.bms", ChartGolden.bms(r, pms), r.nextInt(3), new int[] {1, 2, 3, 1, 2, 3, 1, 2});
    }

    /** An ordinary chart with all kinds of notes. */
    public static SampleChart playable(Random r, Mode mode) {
        return playable(r, mode, 2 + r.nextInt(7), 0.02 + r.nextDouble() * 0.25);
    }

    public static SampleChart playable(Random r, Mode mode, int measures, double density) {
        return mode == Mode.KEYBOARD_24K || mode == Mode.KEYBOARD_24K_DOUBLE || mode == Mode.POPN_5K
                ? bmson(r, mode, measures, density) : bms(r, mode, measures, density);
    }

    private static SampleChart bms(Random r, Mode mode, int measures, double density) {
        boolean pms = mode == Mode.POPN_9K;
        var text = new StringBuilder("#PLAYER 1\n#TITLE sample\n#BPM " + (90 + r.nextInt(160)) + "\n");
        if (r.nextInt(6) > 0) text.append("#RANK ").append(r.nextInt(5)).append('\n');
        if (r.nextInt(6) == 0) text.append("#DEFEXRANK ").append(40 + r.nextInt(100)).append('\n');
        if (r.nextInt(5) > 0) text.append("#TOTAL ").append(80 + r.nextInt(400)).append('\n');
        if (r.nextInt(3) == 0) text.append("#LNMODE ").append(1 + r.nextInt(3)).append('\n');
        boolean lnobj = r.nextInt(4) == 0;
        if (lnobj) text.append("#LNOBJ ZZ\n");
        text.append("#BPM01 ").append(60 + r.nextInt(300)).append(".5\n#STOP01 ").append(1 + r.nextInt(96)).append('\n');
        for (int i = 1; i < 20; i++) text.append(String.format("#WAV%02d s%d.wav\n", i, i));
        String[] lanes = switch (mode) {
            case BEAT_5K -> "1,2,3,4,5,6".split(",");
            case BEAT_10K -> "1,2,3,4,5,6,+1,+2,+3,+4,+5,+6".split(",");
            case BEAT_14K -> "1,2,3,4,5,6,8,9,+1,+2,+3,+4,+5,+6,+8,+9".split(",");
            case POPN_9K -> "1,2,3,4,5,+2,+3,+4,+5".split(",");
            default -> "1,2,3,4,5,6,8,9".split(",");
        };
        int grid = r.nextBoolean() ? 16 : 24;
        for (int measure = 0; measure < measures; measure++) {
            if (r.nextInt(5) == 0) text.append(String.format("#%03d02:%s\n", measure, r.nextBoolean() ? "0.75" : "1.5"));
            if (r.nextInt(5) == 0) text.append(String.format("#%03d08:%s\n", measure, "0001"));
            if (r.nextInt(5) == 0) text.append(String.format("#%03d09:%s\n", measure, "000100"));
            text.append(String.format("#%03d01:%02d00\n", measure, 1 + r.nextInt(19)));
        }
        for (String lane : lanes) {
            boolean second = lane.startsWith("+");
            String key = second ? lane.substring(1) : lane;
            boolean held = false;
            // The first note of each mode's last key makes the decoder choose the mode
            for (int measure = 0; measure < measures; measure++) {
                var notes = new StringBuilder();
                var longs = new StringBuilder();
                var hidden = new StringBuilder();
                var mines = new StringBuilder();
                boolean started = false;
                for (int i = 0; i < grid; i++) {
                    boolean any = r.nextDouble() < density || measure == measures / 2 && i == 0;
                    int kind = any ? r.nextInt(20) : -1;
                    boolean end = any && (held || kind < 3);
                    notes.append(any && !end && kind > 4 ? lnobj && started && kind == 19 ? "ZZ" : String.format("%02d", 1 + r.nextInt(19)) : "00");
                    if (any && !end && kind > 4) started = true;
                    longs.append(end ? "01" : "00");
                    if (end) held = !held;
                    hidden.append(any && kind == 3 && !end ? "02" : "00");
                    mines.append(any && kind == 4 && !end ? r.nextInt(8) == 0 ? "ZZ" : String.format("%02d", 1 + r.nextInt(60)) : "00");
                }
                append(text, measure, second ? "2" : "1", key, notes);
                append(text, measure, second ? "6" : "5", key, longs);
                append(text, measure, second ? "4" : "3", key, hidden);
                append(text, measure, second ? "E" : "D", key, mines);
            }
            if (held) text.append(String.format("#%03d%s%s:01\n", measures, second ? "6" : "5", key));
        }
        return new SampleChart(false, pms ? "a.pms" : "a.bms", text.toString().getBytes(StandardCharsets.US_ASCII), r.nextInt(3), new int[0]);
    }

    private static void append(StringBuilder text, int measure, String channel, String key, StringBuilder data) {
        if (!data.toString().matches("0*")) text.append(String.format("#%03d%s%s:%s\n", measure, channel, key, data));
    }

    private static SampleChart bmson(Random r, Mode mode, int measures, double density) {
        var text = new StringBuilder("{\"version\":\"1.0.0\",\"info\":{\"title\":\"sample\",\"artist\":\"a\",\"genre\":\"g\",\"mode_hint\":\"" + mode.hint
                + "\",\"init_bpm\":" + (90 + r.nextInt(160)) + ",\"judge_rank\":" + (50 + r.nextInt(100)) + ",\"total\":" + (80 + r.nextInt(100))
                + ",\"ln_type\":" + r.nextInt(4) + ",\"resolution\":240},\"lines\":[");
        for (int i = 0; i <= measures; i++) text.append(i > 0 ? "," : "").append("{\"y\":").append(i * 960).append('}');
        text.append("],\"bpm_events\":[{\"y\":960,\"bpm\":").append(80 + r.nextInt(200)).append("}],\"stop_events\":[{\"y\":1200,\"duration\":120}],\"sound_channels\":[{\"name\":\"a.wav\",\"notes\":[");
        boolean first = true;
        for (int lane = 0; lane < mode.key; lane++) {
            for (int y = 0; y < measures * 960; y += 60) {
                if (r.nextDouble() >= density && !(lane == 0 && y == 960)) continue;
                int length = r.nextInt(5) == 0 ? 60 * (1 + r.nextInt(8)) : 0;
                text.append(first ? "" : ",").append("{\"x\":").append(lane + 1).append(",\"y\":").append(y)
                        .append(",\"l\":").append(length).append(",\"c\":false}");
                first = false;
                y += length;
            }
        }
        text.append("]}]}");
        return new SampleChart(true, "a.bmson", text.toString().getBytes(StandardCharsets.US_ASCII), r.nextInt(3), null);
    }
}
