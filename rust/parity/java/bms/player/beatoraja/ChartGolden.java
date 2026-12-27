package bms.player.beatoraja;

import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.HexFormat;
import java.util.Random;

import bms.model.BMSDecoder;
import bms.model.BMSModel;
import bms.model.BMSModelUtils;
import bms.model.BMSONDecoder;
import bms.model.ByteArrayChartSource;
import bms.model.ChartInformation;
import bms.model.EventLane;
import bms.model.Lane;
import bms.model.Mode;
import bms.model.Note;
import bms.model.TimeLine;

/** Decodes random charts and the charts of the Java tests. */
public final class ChartGolden {
    private ChartGolden() {
    }

    public static void write(Golden g) {
        java.util.logging.Logger.getGlobal().setLevel(java.util.logging.Level.OFF);
        for (Mode mode : Mode.values())
            g.line("mode", mode.ordinal(), "=", mode.name(), mode.id, mode.hint, mode.player, mode.key, mode.scratchKey);
        encodings(g);
        for (int i = 0; i < 260; i++) {
            Random r = new Random(g.random.nextLong());
            boolean pms = r.nextInt(6) == 0;
            byte[] chart = bms(r, pms);
            int[] randoms = new int[r.nextInt(12) == 0 ? 0 : 8];
            for (int j = 0; j < randoms.length; j++) randoms[j] = 1 + r.nextInt(3);
            decode(g, r, "bms", chart, pms ? "a.PMS" : "a.bms", r.nextInt(3), randoms);
        }
        for (int i = 0; i < 200; i++) {
            Random r = new Random(g.random.nextLong());
            decode(g, r, "bmson", bmson(r), "a.bmson", r.nextInt(3), null);
        }
        try (var files = Files.walk(Path.of("../../test/resources"))) {
            for (Path path : files.filter(p -> p.toString().matches(".*\\.(bms|pms)")).sorted().toList()) {
                String name = Path.of("../..").relativize(path).toString().replace('\\', '/');
                byte[] data = Files.readAllBytes(path);
                result(g, new Random(1), "file", name, data, name, 0, new int[0]);
            }
        } catch (java.io.IOException e) {
            throw new java.io.UncheckedIOException(e);
        }
    }

    private static void encodings(Golden g) {
        for (String name : new String[] {"MS932", "EUC-KR", "MS949"}) {
            Charset charset = Charset.forName(name);
            for (int first = 0; first < 256; first++) {
                var text = new StringBuilder();
                for (int second = 0; second < 256; second++)
                    text.append(new String(new byte[] {(byte) first, (byte) second, 'a', (byte) first}, charset));
                g.line("decode", charset.name(), first, "=", ChartDump.hash(text.toString()));
            }
        }
        String[] names = {"MS932", "EUC-KR", "MS949", "UTF-8", "UTF-16BE", "UTF-16LE", "UTF-32BE", "UTF-32LE"};
        for (int i = 0; i < 600; i++) {
            Random r = g.random;
            byte[] bytes;
            if (i % 3 == 0) {
                bytes = new byte[r.nextInt(40)];
                r.nextBytes(bytes);
                if (r.nextBoolean() && bytes.length > 0) bytes[r.nextInt(bytes.length)] = '\n';
            } else {
                String text = title(r) + (r.nextInt(5) > 0 ? "\n" : "") + title(r) + (r.nextBoolean() ? "#a\r\n" : "");
                bytes = text.getBytes(Charset.forName(names[r.nextInt(names.length)]));
                if (i % 3 == 2 && bytes.length > 0) {
                    // truncated or damaged
                    if (r.nextBoolean()) bytes = java.util.Arrays.copyOf(bytes, 1 + r.nextInt(bytes.length));
                    else bytes[r.nextInt(bytes.length)] = (byte) r.nextInt(256);
                }
            }
            g.line("detect", hex(bytes), "=", Charset.forName(new BMSDecoder().detectEncoding(bytes)).name());
        }
    }

    private static String hex(byte[] bytes) {
        return bytes.length == 0 ? "-" : HexFormat.of().formatHex(bytes);
    }

    private static void decode(Golden g, Random r, String kind, byte[] chart, String location, int lntype, int[] randoms) {
        result(g, r, kind, hex(chart), chart, location, lntype, randoms);
    }

    private static void result(Golden g, Random r, String kind, String chart, byte[] data, String location, int lntype, int[] randoms) {
        var info = new ChartInformation(new ByteArrayChartSource(location, data), lntype, randoms);
        var decoder = kind.equals("bmson") ? new BMSONDecoder(0) : new BMSDecoder(0);
        BMSModel model = decoder.decode(info);
        int start = r.nextInt(3000), end = start + 1 + r.nextInt(5000);
        float freq = 0.5f + r.nextFloat();
        int margin = r.nextInt(6000);
        String log = ChartDump.log(decoder.getDecodeLog());
        if (model == null) {
            // The JSON parser has its own messages.
            boolean json = log.contains("BMSONの解析") || log.contains("何らかの異常");
            g.line(kind, chart, location, lntype, randoms == null ? "null" : randoms, start, end, freq, margin, "=",
                    json ? "invalid" : ChartDump.hash(log));
            return;
        }
        int[] totals = new int[18];
        for (int type = 0; type < 6; type++)
            for (int side = 0; side < 3; side++)
                totals[type * 3 + side] = BMSModelUtils.getTotalNotes(model, start, end, type, side);
        String header = ChartDump.hash(ChartDump.header(model)), timelines = ChartDump.hash(ChartDump.timelines(model));
        String chartString = ChartDump.hash(model.toChartString()), lanes = ChartDump.hash(lanes(model, r));
        int notes = model.getTotalNotes(), last = model.getLastTime(), lastNote = model.getLastNoteTime();
        double min = model.getMinBPM(), max = model.getMaxBPM();
        double density = BMSModelUtils.getMaxNotesPerTime(model, 1000);
        double average = new BMSModelUtils().getAverageNotesPerTime(model, start, end);
        String flags = (model.containsLongNote() ? "1" : "0") + (model.containsUndefinedLongNote() ? "1" : "0")
                + (model.containsMineNote() ? "1" : "0");
        BMSModelUtils.changeFrequency(model, freq);
        String changed = ChartDump.hash(ChartDump.timelines(model));
        BMSModel delayed = decoder.decode(info);
        long delay = BMSModelUtils.setStartNoteTime(delayed, margin);
        g.line(kind, chart, location, lntype, randoms == null ? "null" : randoms, start, end, freq, margin, "=", header,
                timelines, ChartDump.hash(log), chartString, lanes, totals, notes, last, lastNote, min, max, density, average,
                flags, changed, delay, ChartDump.hash(ChartDump.timelines(delayed)));
    }

    private static String lanes(BMSModel model, Random r) {
        var text = new StringBuilder();
        int[] marks = {0, 700, 3000, 1500, 100000, 10};
        for (Lane lane : model.getLanes()) {
            text.append(lane.getNotes().length).append(' ').append(lane.getHiddens().length);
            for (int mark : marks) {
                lane.mark(mark);
                for (int i = 0; i < 2; i++) {
                    time(text, lane.getNote());
                    time(text, lane.getHidden());
                }
                lane.reset();
                time(text, lane.getNote());
            }
            text.append('\n');
        }
        EventLane events = model.getEventLane();
        text.append(events.getSections().length).append(' ').append(events.getBpmChanges().length).append(' ')
                .append(events.getStops().length);
        for (int mark : marks) {
            events.mark(mark);
            for (int i = 0; i < 2; i++) {
                time(text, events.getSection());
                time(text, events.getBpm());
                time(text, events.getStop());
            }
            events.reset();
            time(text, events.getBpm());
        }
        return text.toString();
    }

    private static void time(StringBuilder text, Note note) {
        text.append(' ').append(note == null ? "x" : note.getMicroTime());
    }

    private static void time(StringBuilder text, TimeLine timeline) {
        text.append(' ').append(timeline == null ? "x" : timeline.getMicroTime());
    }

    private static String title(Random r) {
        String[] parts = {"beat", "音楽", "ソフト能", "가나다", "똠방각하", "ｶﾅ", "①", "≒", "Ünï", "🎵", " ", "髙", "#", "x"};
        var text = new StringBuilder();
        for (int i = r.nextInt(5); i >= 0; i--) text.append(parts[r.nextInt(parts.length)]);
        return text.toString();
    }

    private static final String DIGITS = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

    private static byte[] bms(Random r, boolean pms) {
        var text = new StringBuilder();
        String eol = r.nextInt(3) == 0 ? "\n" : r.nextInt(8) == 0 ? "\r" : "\r\n";
        String[] ids = {"01", "02", "0A", "0a", "zz", "ZZ", "1b", "1B", "AA"};
        if (r.nextInt(4) == 0) text.append("#BASE ").append(pick(r, "62", "62", "36", "16", "x")).append(eol);
        else if (r.nextInt(20) == 0) text.append("#BASE").append(eol);
        String[] headers = {"#PLAYER 1", "#PLAYER 2", "#PLAYER 3", "#PLAYER x", "#GENRE " + title(r), "#TITLE " + title(r),
                "#title  lower case ", "#SUBTITLE " + title(r), "#ARTIST " + title(r), "#SUBARTIST " + title(r), "#PLAYLEVEL 12",
                "#PLAYLEVEL ★", "#RANK " + (r.nextInt(7) - 1), "#RANK a", "#DEFEXRANK " + (r.nextInt(200) - 5), "#DEFEXRANK .",
                "#TOTAL " + r.nextInt(400), "#TOTAL 0", "#TOTAL 1e2", "#TOTAL NaN", "#TOTAL abc", "#VOLWAV 80", "#VOLWAV v",
                "#STAGEFILE a\\b.png", "#BACKBMP c.bmp", "#PREVIEW p\\q.ogg", "#LNMODE " + r.nextInt(5), "#LNMODE ?", "#DIFFICULTY 4",
                "#DIFFICULTY ４", "#DIFFICULTY", "#BANNER b.png", "#COMMENT \"hi\"", "%URL http://example.com", "@KEY value", "%X", "text",
                "#", "", "#0011:01", "#00x11:01", "#BPM", "#BPM -1", "#BPM x", "#BPM01 0", "#BPM+1 100", "#BPM01 y", "#WAV01", "#WAV-1 a.wav",
                "#BMP01", "#BMP?1 a.bmp", "#STOP01", "#STOP*1 10", "#STOP01 s", "#STOP01 -96", "#STOP*1 -96", "#SCROLL01 ", "#SCROLL!1 2",
                "#SCROLL01 q", "#SPEED01 ", "#SPEED!1 2", "#SPEED01 q", "#ENDIF", "#ENDRANDOM", "#IF 1", "#RANDOM x", "#EXRANK01 20",
                "#PATH_WAV c:\\", "#00011", "#0001Q:01", "#00102:0", "#00102:-1", "#00102:1e400"};
        if (r.nextInt(30) > 0) text.append("#BPM ").append(pick(r, "120", "150.5", "0.5", "60000", " 133.33 ")).append(eol);
        for (int i = r.nextInt(25); i > 0; i--) text.append(headers[r.nextInt(headers.length)]).append(eol);
        for (String id : ids) {
            if (r.nextInt(6) > 0) text.append("#WAV").append(id).append(" ").append(id).append("\\s").append(r.nextInt(9)).append(".wav").append(eol);
            if (r.nextBoolean()) text.append("#BMP").append(id).append(" ").append(id).append(".png").append(eol);
            if (r.nextBoolean()) text.append("#BPM").append(id).append(" ").append(pick(r, "240", "75.25", "1", "999999")).append(eol);
            if (r.nextBoolean()) text.append("#STOP").append(id).append(" ").append(pick(r, "192", "48", "1", "0", "33.3")).append(eol);
            if (r.nextBoolean()) text.append("#SCROLL").append(id).append(" ").append(pick(r, "1", "0.5", "-1", "0")).append(eol);
            if (r.nextBoolean()) text.append("#SPEED").append(id).append(" ").append(pick(r, "1", "0.5", "2.25")).append(eol);
        }
        if (r.nextInt(6) == 0) text.append("#WAV00 mine.wav").append(eol);
        if (r.nextInt(8) == 0) text.append("#BMP00 poor.png").append(eol);
        if (r.nextInt(3) == 0) text.append("#LNOBJ ").append(pick(r, "ZZ", "zz", "AA", "1B", "Z", "*")).append(eol);
        int bars = 1 + r.nextInt(5);
        int keys = 2 + r.nextInt(3);
        String keyChannels = pms ? "12345" : r.nextInt(3) == 0 ? "123456" : "12345689";
        boolean ln = r.nextInt(3) > 0, mines = r.nextInt(3) == 0, second = pms ? r.nextInt(3) > 0 : r.nextInt(4) == 0;
        for (int bar = 0; bar < bars; bar++) {
            int depth = 0;
            for (int i = 4 + r.nextInt(14); i > 0; i--) {
                if (r.nextInt(30) == 0) {
                    text.append(pick(r, "#RANDOM 3", "#random 2", "#ENDRANDOM")).append(eol);
                    continue;
                }
                if (r.nextInt(12) == 0) {
                    text.append("#IF ").append(1 + r.nextInt(3)).append(eol);
                    depth++;
                }
                String channel;
                int kind = r.nextInt(24);
                if (kind < 14) {
                    char key = keyChannels.charAt(r.nextInt(Math.min(keys, keyChannels.length())));
                    if (r.nextInt(8) == 0) key = "123456789".charAt(r.nextInt(9));
                    String types = second ? "1221" : "1111";
                    char type = types.charAt(r.nextInt(4));
                    int variant = r.nextInt(10);
                    if (variant == 0) type = type == '1' ? '3' : '4';
                    else if (ln && variant < 6) type = type == '1' ? '5' : '6';
                    else if (mines && variant < 8) type = type == '1' ? 'D' : 'E';
                    channel = "" + type + key;
                } else {
                    channel = pick(r, "01", "01", "02", "03", "04", "06", "07", "08", "09", "SC", "SP");
                }
                text.append(String.format("#%03d%s:", bar, channel));
                if (channel.equals("02")) {
                    text.append(pick(r, "1", "0.75", "2", "0.5", "x", "0", " 1.5"));
                } else {
                    int split = 1 << r.nextInt(5);
                    if (r.nextInt(6) == 0) split = 3;
                    for (int j = 0; j < split; j++) {
                        if (r.nextInt(3) > 0) text.append("00");
                        else if (r.nextInt(25) == 0) text.append(pick(r, "*1", "0-", "あ"));
                        else if (r.nextInt(10) == 0) text.append(DIGITS.charAt(r.nextInt(62))).append(DIGITS.charAt(r.nextInt(62)));
                        else text.append(ids[r.nextInt(ids.length)]);
                    }
                    if (r.nextInt(20) == 0) text.append('0');
                }
                text.append(eol);
                if (depth > 0 && r.nextInt(3) == 0) {
                    text.append("#ENDIF").append(eol);
                    depth--;
                }
            }
            for (; depth > 0 && r.nextInt(8) > 0; depth--) text.append("#ENDIF").append(eol);
        }
        if (r.nextInt(10) == 0) text.append("#99904:01").append(eol);
        String charset = pick(r, "MS932", "MS932", "MS932", "EUC-KR", "MS949", "UTF-8", "BOM", "UTF-16LE");
        if (charset.equals("BOM")) return ("\uFEFF" + text).getBytes(StandardCharsets.UTF_8);
        if (charset.equals("UTF-16LE")) return ("\uFEFF" + text).getBytes(StandardCharsets.UTF_16LE);
        return text.toString().getBytes(Charset.forName(charset));
    }

    private static String pick(Random r, String... values) {
        return values[r.nextInt(values.length)];
    }

    private static final int[] TICKS = {0, 0, 60, 120, 240, 240, 480, 720, 960, 1200, 1500};

    private static int y(Random r) {
        return TICKS[r.nextInt(TICKS.length)] + 960 * r.nextInt(3);
    }

    private static String list(Random r, int max, java.util.function.Supplier<String> item) {
        var items = new java.util.StringJoiner(", ", "[", "]");
        for (int i = r.nextInt(max + 1); i > 0; i--) items.add(r.nextInt(300) == 0 ? "null" : item.get());
        return items.toString();
    }

    private static byte[] bmson(Random r) {
        var members = new java.util.ArrayList<String>();
        members.add("\"version\": \"1.0.0\"");
        var info = new java.util.ArrayList<String>();
        String[] texts = {"title", "subtitle", "genre", "artist", "chart_name", "back_image", "eyecatch_image", "banner_image", "preview_music"};
        for (String name : texts)
            if (r.nextInt(3) > 0) info.add("\"" + name + "\": " + pick(r, "\"" + title(r) + "\"", "\"\"", "null", "12.50", "true", "\"\\u3042\\n\\ud83c\\udfb5\""));
        if (r.nextBoolean()) info.add("\"subartists\": " + pick(r, "[]", "null", "[\"a\", \"b\"]", "[null, \"\", 1]"));
        if (r.nextInt(8) > 0) info.add("\"mode_hint\": " + pick(r, "\"beat-7k\"", "\"beat-5k\"", "\"beat-10k\"", "\"beat-14k\"", "\"popn-9k\"", "\"popn-5k\"",
                "\"keyboard-24k\"", "\"generic\"", "null"));
        if (r.nextBoolean()) info.add("\"judge_rank\": " + pick(r, "100", "3", "-1", "null", "75.9", "\"50\"", "\"\"", "0"));
        if (r.nextBoolean()) info.add("\"total\": " + pick(r, "100", "0", "-1.5", "300.25", "\"120\"", "null"));
        if (r.nextInt(20) > 0) info.add("\"init_bpm\": " + pick(r, "120", "130.5", "1e2", "200"));
        if (r.nextBoolean()) info.add("\"level\": " + pick(r, "12", "null", "7.9", "\"3\""));
        if (r.nextInt(3) == 0) info.add("\"resolution\": " + pick(r, "480", "240", "0", "-1", "96"));
        if (r.nextInt(3) == 0) info.add("\"ln_type\": " + r.nextInt(5));
        info.add("\"unknown\": {\"a\": [1, {}]}");
        if (r.nextInt(40) > 0) members.add("\"info\": " + (r.nextInt(40) == 0 ? "null" : "{" + String.join(", ", info) + "}"));
        if (r.nextInt(4) > 0) members.add("\"lines\": " + pick(r, "null", list(r, 4, () -> "{\"y\": " + y(r) + ", \"k\": 0}")));
        if (r.nextBoolean()) members.add("\"bpm_events\": " + list(r, 4, () -> "{\"y\": " + y(r) + ", \"bpm\": " + pick(r, "60", "240.5", "0", "-3") + "}"));
        if (r.nextBoolean()) members.add("\"stop_events\": " + list(r, 4, () -> "{\"y\": " + y(r) + ", \"duration\": " + pick(r, "240", "1", "0", "-3") + "}"));
        if (r.nextBoolean()) members.add("\"scroll_events\": " + list(r, 4, () -> "{\"y\": " + y(r) + pick(r, ", \"rate\": 0.5", ", \"rate\": 2", "") + "}"));
        int lanes = 2 + r.nextInt(r.nextInt(3) == 0 ? 15 : 3);
        java.util.function.Supplier<String> note = () -> {
            String text = "{\"x\": " + pick(r, "0", "null", "" + (1 + r.nextInt(lanes)), "" + (1 + r.nextInt(lanes)), "" + (1 + r.nextInt(lanes)), "" + (1 + r.nextInt(lanes)))
                    + ", \"y\": " + (r.nextInt(400) == 0 ? "-1" : y(r));
            if (r.nextInt(3) == 0) text += ", \"l\": " + pick(r, "240", "480", "480", "960", "0", "-5", r.nextInt(30) == 0 ? "2147483647" : "60");
            if (r.nextInt(3) == 0) text += ", \"c\": " + pick(r, "true", "true", "false", "1", "null");
            if (r.nextInt(6) == 0) text += ", \"t\": " + r.nextInt(5);
            if (r.nextInt(6) == 0) text += ", \"up\": true";
            return text + "}";
        };
        members.add("\"sound_channels\": " + list(r, 5, () -> "{\"name\": " + pick(r, "\"a.wav\"", "\"b.ogg\"", "null") + ", \"notes\": " + (r.nextInt(30) == 0 ? "null" : list(r, 12, note)) + "}"));
        java.util.function.Supplier<String> mine = () -> "{\"name\": \"m.wav\", \"notes\": " + list(r, 5, () -> "{\"x\": " + r.nextInt(lanes + 1) + ", \"y\": " + y(r)
                + pick(r, "", ", \"damage\": 12.5", ", \"damage\": 1") + (r.nextInt(80) == 0 ? ", \"z\": 1" : "") + "}") + "}";
        if (r.nextInt(3) == 0) members.add("\"mine_channels\": " + list(r, 2, mine));
        if (r.nextInt(3) == 0) members.add("\"key_channels\": " + list(r, 2, mine));
        if (r.nextInt(3) == 0) {
            java.util.function.Supplier<String> event = () -> "{\"y\": " + y(r) + ", \"id\": " + r.nextInt(5)
                    + pick(r, "", ", \"id_set\": [1, 3]", ", \"id_set\": null") + pick(r, "", ", \"condition\": \"play\"", ", \"condition\": \"miss\"") + ", \"interval\": " + r.nextInt(3) + "}";
            var bga = new java.util.ArrayList<String>();
            if (r.nextInt(5) > 0) bga.add("\"bga_header\": " + list(r, 4, () -> "{\"id\": " + r.nextInt(5) + ", \"name\": \"" + r.nextInt(9) + ".png\"}"));
            if (r.nextBoolean()) bga.add("\"bga_sequence\": " + list(r, 3, () -> "{\"id\": " + r.nextInt(5) + ", \"sequence\": "
                    + (r.nextInt(30) == 0 ? "null" : list(r, 3, () -> "{\"time\": " + r.nextInt(900) + pick(r, "", ", \"id\": 2") + "}")) + "}"));
            for (String name : new String[] {"bga_events", "layer_events", "poor_events"})
                if (r.nextBoolean()) bga.add("\"" + name + "\": " + list(r, 3, event));
            members.add("\"bga\": " + (r.nextInt(20) == 0 ? "null" : "{" + String.join(", ", bga) + "}"));
        }
        java.util.Collections.shuffle(members, r);
        String text = "{" + String.join(",\n  ", members) + "}";
        // The hash only covers the blocks that the JSON parser has read.
        int blockEnd = 8000 - text.getBytes(StandardCharsets.UTF_8).length;
        if (blockEnd > 0 && r.nextInt(12) == 0) text = " ".repeat(blockEnd + r.nextInt(3) - 1) + text + "\n\n";
        if (r.nextInt(40) == 0) text = text.substring(0, r.nextInt(text.length()));
        if (r.nextInt(25) == 0) text += pick(r, "}", " trailing", "\n");
        byte[] bytes = text.getBytes(r.nextInt(30) == 0 ? StandardCharsets.UTF_16LE : StandardCharsets.UTF_8);
        if (r.nextInt(30) == 0) bytes = ("\uFEFF" + text).getBytes(StandardCharsets.UTF_8);
        if (r.nextInt(60) == 0) bytes[r.nextInt(bytes.length)] = (byte) 0xff;
        return bytes;
    }
}
