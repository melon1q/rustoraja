package bms.player.beatoraja.select;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Base64;
import java.util.Random;

import bms.player.beatoraja.ChartDump;
import bms.player.beatoraja.CourseData;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.TableData;
import bms.player.beatoraja.TableDataAccessor;
import bms.player.beatoraja.TestFiles;
import bms.player.beatoraja.song.SongData;

/** Difficulty tables read from their pages, and courses of songs drawn at random. */
public final class SelectGolden {
    private static final String[] LEVELS = {"0", "1", "2", "10", "11+", "???", "", "a b", "-1", "２"};
    private static final String[] HASHES = {"0123456789abcdef0123456789abcdef", "0123456789ABCDEF0123456789ABCDEF", "11111111111111111111111111111111",
            "2222222222222222222222222", "222222222222222222222222", "short", "33333333333", "3333333333", "a".repeat(64), "B".repeat(64), "c".repeat(20), ""};
    private static final String[] MODES = {"beat-7k", "7k", "popn-9k", "beat-14k", "xyz", "", "keyboard-24k"};
    private static final String[] CONSTRAINTS = {"grade", "grade_mirror", "grade_random", "no_speed", "no_good", "no_great", "gauge_lr2", "gauge_7k", "ln", "cn", "hcn", "unknown", "GRADE"};
    private static final String[] TITLES = {"Title", "曲名", "a \"b\"", "", "x/y"};

    private final Random r;

    private SelectGolden(Random r) {
        this.r = r;
    }

    public static void write(Golden g) {
        try {
            for (int i = 0; i < 500; i++) new SelectGolden(g.random).table(g);
            for (int i = 0; i < 300; i++) new SelectGolden(g.random).course(g);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private String pick(String[] values) {
        return values[r.nextInt(values.length)];
    }

    private static String quote(String text) {
        return '"' + text.replace("\\", "\\\\").replace("\"", "\\\"") + '"';
    }

    /** A value of a type that is rarely not the expected one */
    private String odd(String value) {
        return switch (r.nextInt(250)) {
            case 0 -> "null";
            case 1 -> "12";
            case 2 -> "[]";
            case 3 -> "{}";
            default -> value;
        };
    }

    private String chart(boolean leveled) {
        var members = new ArrayList<String>();
        if (r.nextInt(8) > 0) members.add("\"md5\":" + odd(quote(pick(HASHES))));
        if (r.nextInt(3) == 0) members.add("\"sha256\":" + odd(quote(pick(HASHES))));
        if (leveled && r.nextInt(12) > 0) members.add("\"level\":" + (r.nextInt(4) == 0 ? String.valueOf(r.nextInt(12)) : odd(quote(pick(LEVELS)))));
        if (r.nextInt(4) > 0) members.add("\"title\":" + odd(quote(pick(TITLES))));
        if (r.nextInt(3) > 0) members.add("\"artist\":" + odd(quote(pick(TITLES))));
        if (r.nextInt(4) == 0) members.add("\"mode\":" + odd(quote(pick(MODES))));
        if (r.nextInt(4) == 0) members.add("\"url\":" + odd(quote("http://example.com/a")));
        if (r.nextInt(4) == 0) members.add("\"url_diff\":" + odd(quote("http://example.com/b")));
        if (r.nextInt(6) == 0) members.add("\"ipfs\":" + odd(quote("ipfs1")));
        if (r.nextInt(6) == 0) members.add("\"ipfs_diff\":" + odd(quote("ipfs2")));
        if (r.nextInt(6) == 0) members.add("\"org_md5\":" + (r.nextBoolean() ? odd(quote(pick(HASHES))) : "[" + quote(pick(HASHES)) + "," + odd(quote(pick(HASHES))) + "]"));
        return "{" + String.join(",", members) + "}";
    }

    private String charts(int limit, boolean leveled) {
        var charts = new ArrayList<String>();
        for (int i = r.nextInt(limit); i > 0; i--) charts.add(odd(chart(leveled)));
        return "[" + String.join(",", charts) + "]";
    }

    private String courseSource() {
        var members = new ArrayList<String>();
        if (r.nextInt(6) > 0) members.add("\"name\":" + odd(quote(pick(TITLES))));
        if (r.nextInt(3) > 0) members.add("\"charts\":" + charts(5, false));
        else members.add("\"md5\":[" + quote(pick(HASHES)) + "," + odd(quote(pick(HASHES))) + "]");
        if (r.nextInt(3) > 0) members.add("\"constraint\":[" + quote(pick(CONSTRAINTS)) + "," + quote(pick(CONSTRAINTS)) + "]");
        if (r.nextInt(3) > 0) members.add("\"trophy\":[{\"name\":" + odd(quote("gold")) + ",\"missrate\":" + odd("2.5") + ",\"scorerate\":" + r.nextInt(100) + "}]");
        return "{" + String.join(",", members) + "}";
    }

    private String courses() {
        return "[" + courseSource() + "," + courseSource() + "]";
    }

    private String header(int data) {
        var members = new ArrayList<String>();
        if (r.nextInt(30) > 0) members.add("\"name\":" + odd(quote("Table " + r.nextInt(5))));
        if (r.nextInt(30) > 0) members.add("\"symbol\":" + odd(quote(new String[] {"sl", "★", ""}[r.nextInt(3)])));
        if (r.nextInt(6) == 0) members.add("\"tag\":" + odd(quote("tag")));
        if (r.nextInt(3) == 0) members.add("\"mode\":" + odd(quote(pick(MODES))));
        var urls = new ArrayList<String>();
        for (int i = 0; i < data; i++) urls.add(odd(quote("data" + i + ".json")));
        if (r.nextInt(12) == 0) urls.add(quote(pick(new String[] {"missing.json", " ", "head.json"})));
        members.add("\"data_url\":" + (urls.size() == 1 && r.nextBoolean() ? urls.get(0) : "[" + String.join(",", urls) + "]"));
        if (r.nextInt(4) == 0) members.add("\"data_rule\":[{\"1\":\"2\",\"2\":\"\"},{\"10\":" + odd("\"1\"") + "}]");
        if (r.nextInt(3) == 0) members.add("\"level_order\":[" + quote(pick(LEVELS)) + "," + odd(quote(pick(LEVELS))) + "," + r.nextInt(3) + "]");
        switch (r.nextInt(6)) {
            case 0 -> members.add("\"course\":" + courses());
            case 1 -> members.add("\"course\":[" + courses() + "," + odd(courses()) + "]");
            case 2 -> members.add("\"grade\":" + courses());
            case 3 -> members.add("\"course\":" + odd("[]"));
            default -> { }
        }
        return "{" + String.join(",", members) + "}";
    }

    private void file(Golden g, Path root, String name, String text) throws Exception {
        Files.writeString(root.resolve(name), text);
        g.line("file", name, Base64.getUrlEncoder().withoutPadding().encodeToString(text.getBytes(StandardCharsets.UTF_8)));
    }

    private void table(Golden g) throws Exception {
        Path root = Files.createTempDirectory("table-golden");
        try {
            g.line("new_table");
            int data = 1 + r.nextInt(3) / 2;
            file(g, root, "head.json", header(data));
            for (int i = 0; i < data; i++) file(g, root, "data" + i + ".json", r.nextInt(40) == 0 ? "[{" : odd(charts(14, true)));
            String meta = new String[] {"<meta name=\"bmstable\" content=\"head.json\" />", "<META content='head.json' NAME='BMSTable'>", "<meta name=\"other\" content=\"x.json\">", "<meta name = \"bmstable\" content = \"./head.json\">"}[r.nextInt(4)];
            file(g, root, "table.html", "<html>\n<head>" + (r.nextBoolean() ? "\r\n" : "") + meta + "\n</head></html>");
            for (String page : new String[] {"head.json", "table.html"}) {
                String url = root.resolve(page).toUri().toString();
                var error = System.err;
                TableData table;
                try {
                    if (System.getProperty("show") == null) System.setErr(new java.io.PrintStream(java.io.OutputStream.nullOutputStream()));
                    table = new TableDataAccessor.DifficultyTableAccessor(root.toString(), url).read();
                } finally {
                    System.setErr(error);
                }
                g.line("table", page, "=", table == null ? "null" : ChartDump.hash(describe(table)));
            }
        } finally {
            TestFiles.deleteTree(root);
        }
    }

    private static String describe(SongData song) {
        return String.join("|", song.getMd5(), song.getSha256(), song.getTitle(), song.getArtist(), String.valueOf(song.getMode()), song.getUrl(), song.getIpfs(),
                song.getOrg_md5() == null ? "null" : String.join(",", song.getOrg_md5()), song.getAppendurl(), song.getAppendIpfs()) + "\n";
    }

    private static String describe(TableData table) {
        var text = new StringBuilder(table.getName() + "|" + table.getTag() + "\n");
        for (var folder : table.getFolder()) {
            text.append("folder ").append(folder.getName()).append('\n');
            for (var song : folder.getSong()) text.append(describe(song));
        }
        for (var course : table.getCourse()) {
            text.append("course ").append(course.getName()).append(Arrays.stream(course.getConstraint()).map(c -> " " + c).reduce("", String::concat)).append('\n');
            for (var song : course.getSong()) text.append(describe(song));
            for (var trophy : course.getTrophy()) text.append(trophy.getName()).append(' ').append(Float.floatToIntBits(trophy.getMissrate())).append(' ').append(Float.floatToIntBits(trophy.getScorerate())).append('\n');
        }
        return text.toString();
    }

    /** The candidates of a stage are the songs whose number is a multiple of its "SQL". */
    private void course(Golden g) throws Exception {
        long seed = r.nextLong();
        var random = new Random(seed);
        var course = new RandomCourseData();
        var field = RandomCourseData.class.getDeclaredField("random");
        field.setAccessible(true);
        field.set(course, random);
        var draw = RandomCourseData.class.getDeclaredMethod("lotterySongData", int.class, SongData[].class, SongData[].class, boolean.class);
        draw.setAccessible(true);
        boolean distinct = r.nextBoolean();
        int count = 1 + r.nextInt(5);
        int[] stages = r.ints(1 + r.nextInt(5), 0, 7).toArray();
        var drawn = new SongData[stages.length];
        SongData[] candidates = SongData.EMPTY;
        for (int i = 0; i < stages.length; i++) {
            if (stages[i] > 0 || i == 0) {
                var list = new ArrayList<SongData>();
                for (int n = 1; n <= count; n++) {
                    if (n % Math.max(1, stages[i]) != 0) continue;
                    var song = new SongData();
                    song.setSha256("s" + n);
                    list.add(song);
                }
                candidates = list.toArray(SongData[]::new);
            }
            draw.invoke(course, i, drawn, candidates, distinct);
        }
        g.line("draw", seed, distinct, count, stages, "=", Arrays.stream(drawn).map(s -> s == null ? "-" : s.getSha256()).reduce("", String::concat));
    }
}
