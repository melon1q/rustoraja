package bms.player.beatoraja.song;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.attribute.FileTime;
import java.sql.DriverManager;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Base64;
import java.util.HashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.TreeMap;
import java.util.TreeSet;
import java.util.stream.Collectors;
import java.util.stream.Stream;
import java.util.zip.ZipEntry;
import java.util.zip.ZipOutputStream;

import bms.player.beatoraja.ChartDump;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.Config.SongArchiveExtractMode;
import bms.player.beatoraja.TestFiles;
import bms.player.beatoraja.ir.IRReviewState;
import bms.player.beatoraja.song.SQLiteSongDatabaseAccessor.SongUpdaterType;
import bms.player.beatoraja.song.SongDatabaseAccessor.ScoringSource;
import bms.player.beatoraja.song.SongDatabaseAccessor.ScoringTarget;

/** The song database while songs are added, changed and removed, and what is found in it. */
public final class SongDatabaseGolden {
    private static final long RECENT = 1_700_000_000L;
    private static final String[] FOLDERS = {"songs/a", "songs/b", "songs/b/c", "songs/a_b", "songs/axb", "more/x", "more/x/y", "more2/z", "songs", "songs/曲", "songs/.hidden", "songs/b/c/d/e"};
    private static final String[] CHARTS = {"n.bms", "H.BME", "a.bml", "p.pms", "譜面.bms", "j.bmson", ".dot.bms", "m.bms"};
    private static final String[] RESOURCES = {"a.wav", "b.ogg", "c.mp3", "bg.bmp", "bg.png", "stage.png", "se/d.wav", "readme.txt", "SE/D.WAV", "preview.ogg"};
    private static final String[] TITLES = {"Song", "Song [NORMAL]", "Another Song", "曲名", "x INSANE", "Leggendaria", "100%", "a_b", ""};
    private static final String[] SUBTITLES = {"", "", "[hyper]", "BEGINNER", "[SP ANOTHER]", "insane mix"};

    private final Golden g;
    private final Random r;
    private final Path root;
    private final TreeMap<String, Long> times = new TreeMap<>();
    private final Map<String, byte[]> written = new HashMap<>();
    private long clock = 1_500_000_000L;

    private SongDatabaseGolden(Golden g, Path root) {
        this.g = g;
        this.r = g.random;
        this.root = root;
    }

    public static void write(Golden g) {
        try {
            for (int run = 0; run < 24; run++) {
                Path root = Files.createTempDirectory("song-database-golden");
                try {
                    new SongDatabaseGolden(g, root).run(run);
                } finally {
                    TestFiles.deleteTree(root);
                }
            }
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static String encode(byte[] data) {
        return data.length == 0 ? "-" : Base64.getUrlEncoder().withoutPadding().encodeToString(data);
    }

    private static String encode(String text) {
        return encode(text.getBytes(StandardCharsets.UTF_8));
    }

    private void touch(String name) {
        for (Path path = Path.of(name); path != null; path = path.getParent()) times.put(path.toString(), ++clock);
    }

    private void file(String name, byte[] data) throws IOException {
        Path file = root.resolve(name);
        if (Files.isDirectory(file)) return;
        Files.createDirectories(file.getParent());
        Files.write(file, data);
        written.put(name, data);
        touch(name);
        g.line("file", name, encode(data));
    }

    private void remove(String name) throws IOException {
        Path path = root.resolve(name);
        if (!Files.exists(path)) return;
        TestFiles.deleteTree(path);
        times.keySet().removeIf(key -> key.equals(name) || key.startsWith(name + "/"));
        written.keySet().removeIf(key -> key.equals(name) || key.startsWith(name + "/"));
        touch(Path.of(name).getParent().toString());
        g.line("remove", name);
    }

    private void setTimes() throws IOException {
        var text = new StringBuilder();
        for (var entry : times.entrySet()) {
            Path path = root.resolve(entry.getKey());
            if (Files.exists(path)) Files.setLastModifiedTime(path, FileTime.fromMillis(entry.getValue() * 1000));
            text.append(entry.getKey()).append(':').append(entry.getValue()).append('|');
        }
        g.line("times", text.toString());
    }

    private byte[] chart(String name) {
        if (r.nextInt(12) == 0) return (r.nextBoolean() ? "" : "#TITLE nothing\n").getBytes();
        var text = new StringBuilder();
        String title = TITLES[r.nextInt(TITLES.length)], subtitle = SUBTITLES[r.nextInt(SUBTITLES.length)];
        if (name.endsWith(".bmson")) {
            text.append("{\"version\":\"1.0.0\",\"info\":{\"title\":\"").append(title).append("\",\"subtitle\":\"").append(subtitle).append("\",\"artist\":\"A\",\"genre\":\"G\",\"level\":").append(r.nextInt(13))
                    .append(",\"init_bpm\":").append(100 + r.nextInt(100)).append(",\"total\":100,\"judge_rank\":100,\"resolution\":240,\"banner_image\":\"bg.png\",\"preview_music\":\"").append(r.nextInt(2) == 0 ? "" : "preview.wav").append("\"},\"sound_channels\":[{\"name\":\"")
                    .append(RESOURCES[r.nextInt(3)]).append("\",\"notes\":[");
            for (int i = 0; i < 3 + r.nextInt(6); i++) text.append(i == 0 ? "" : ",").append("{\"x\":").append(1 + r.nextInt(8)).append(",\"y\":").append(i * 240).append(",\"l\":").append(r.nextInt(4) == 0 ? 120 : 0).append(",\"c\":false}");
            return text.append("]}]}").toString().getBytes(StandardCharsets.UTF_8);
        }
        text.append("#PLAYER 1\n#TITLE ").append(title).append("\n#SUBTITLE ").append(subtitle).append("\n#ARTIST artist").append(r.nextInt(3)).append("\n#GENRE G\n#BPM ").append(100 + r.nextInt(100)).append("\n#PLAYLEVEL ").append(r.nextInt(13)).append("\n#TOTAL 200\n#RANK ").append(r.nextInt(4)).append('\n');
        if (r.nextInt(3) == 0) text.append("#DIFFICULTY ").append(1 + r.nextInt(5)).append('\n');
        if (r.nextInt(3) == 0) text.append("#STAGEFILE stage.png\n");
        if (r.nextInt(4) == 0) text.append("#PREVIEW ").append(new String[] {"preview.wav", "se/d.wav", "nothing", "a.wav", "./preview.mp3"}[r.nextInt(5)]).append('\n');
        if (r.nextInt(10) > 0) text.append("#WAV01 a.wav\n");
        if (r.nextInt(2) == 0) text.append("#WAV02 b.wav\n#WAV03 se\\d.wav\n");
        if (r.nextInt(2) == 0) text.append("#BMP01 bg.bmp\n#00104:01\n");
        if (r.nextInt(8) > 0) {
            for (int measure = 1; measure < 3 + r.nextInt(40); measure++)
                text.append(String.format("#%03d%d%d:", measure, 1, 1 + r.nextInt(6))).append("010203000201".repeat(1 + r.nextInt(3)), 0, 12).append('\n');
        }
        if (r.nextInt(4) == 0) text.append("#00151:01000100\n");
        if (r.nextInt(4) == 0) text.append("#LNMODE ").append(1 + r.nextInt(3)).append("\n#00252:0100000001\n");
        String charset = r.nextInt(3) == 0 ? "UTF-8" : "MS932";
        return text.toString().getBytes(java.nio.charset.Charset.forName(charset));
    }

    private byte[] archive() throws IOException {
        var bytes = new ByteArrayOutputStream();
        String folder = r.nextBoolean() ? "in/" : r.nextBoolean() ? "" : "deep/in/";
        try (var zip = new ZipOutputStream(bytes)) {
            for (String name : Stream.concat(Stream.of(CHARTS).filter(n -> r.nextInt(3) == 0), Stream.of(RESOURCES).filter(n -> r.nextInt(3) == 0)).toList()) {
                boolean isChart = List.of(CHARTS).contains(name);
                zip.putNextEntry(new ZipEntry((r.nextInt(12) == 0 ? "" : folder) + name));
                zip.write(isChart ? chart(name) : new byte[] {1});
                zip.closeEntry();
            }
            zip.putNextEntry(new ZipEntry(folder + "last.wav"));
            zip.closeEntry();
        }
        byte[] data = bytes.toByteArray();
        return r.nextInt(15) == 0 ? Arrays.copyOf(data, data.length / 2) : data;
    }

    private void change() throws IOException {
        String folder = FOLDERS[r.nextInt(FOLDERS.length)];
        switch (r.nextInt(9)) {
            case 0, 1, 2 -> {
                String name = CHARTS[r.nextInt(CHARTS.length)];
                var known = written.values().stream().filter(data -> data.length > 30).toList();
                file(folder + "/" + name, r.nextInt(5) == 0 && !known.isEmpty() && !name.endsWith("n") ? copy() : chart(name));
            }
            case 3, 4 -> file(folder + "/" + RESOURCES[r.nextInt(RESOURCES.length)], new byte[] {1});
            case 5 -> file(folder + "/" + (r.nextBoolean() ? "pack.zip" : "Pack2.ZIP"), archive());
            case 6 -> {
                if (r.nextInt(3) == 0) remove(folder.equals("songs") ? "songs/a" : folder);
            }
            default -> {
                var names = new TreeSet<>(written.keySet());
                if (!names.isEmpty()) remove(names.stream().skip(r.nextInt(names.size())).findFirst().get());
            }
        }
    }

    /** The same chart in another place */
    private byte[] copy() {
        var names = new TreeSet<>(written.keySet());
        names.removeIf(name -> !name.toLowerCase().matches(".*\\.(bms|bme|bml|pms)"));
        return names.isEmpty() ? chart("a.bms") : written.get(names.stream().skip(r.nextInt(names.size())).findFirst().get());
    }

    private void sql(String database, String sql) throws Exception {
        g.line("sql", database, encode(sql));
        try (var connection = DriverManager.getConnection("jdbc:sqlite:" + root.resolve(database)); var statement = connection.createStatement()) {
            statement.executeUpdate(sql);
        }
    }

    private void run(int run) throws Exception {
        boolean reviewed = run % 2 == 0;
        var mode = run % 3 == 0 ? null : run % 6 == 1 ? SongArchiveExtractMode.SONG_DIRECTORY : SongArchiveExtractMode.NO_TEMPORARY_FILES;
        g.line("new", reviewed, mode == null ? "none" : mode.name());
        Files.createDirectories(root.resolve("songs"));
        Files.createDirectories(root.resolve("more"));
        if (run % 4 == 1) old();
        else if (run % 4 == 2) {
            sql("review.db", "CREATE TABLE review (sha256 TEXT NOT NULL, tag TEXT, favorite INTEGER, PRIMARY KEY(sha256))");
            sql("review.db", "INSERT INTO review VALUES ('" + "ab".repeat(32) + "', 'old', 13)");
        }
        var info = new SongInformationAccessor(root.resolve("info.db").toString());
        String reviews = reviewed ? root.resolve("review.db").toString() : null;
        var db = new SQLiteSongDatabaseAccessor(root.resolve("song.db").toString(), new String[0], reviews, SongUpdaterType.BATCHED, mode != null, mode);
        g.line("open", "=", dump());
        var roots = new ArrayList<>(List.of("songs", "more"));
        long rebuild = 1_600_000_000L;
        for (int step = 0; step < 12; step++) {
            for (int i = step == 0 ? 70 : r.nextInt(8); i > 0; i--) change();
            setTimes();
            if (r.nextInt(4) == 0) {
                roots.clear();
                for (String name : new String[] {"songs", "more", "more2", "songs/b", "songs/./a/../b/", "nowhere"}) if (r.nextBoolean()) roots.add(name);
                java.util.Collections.shuffle(roots, r);
            }
            String path = null;
            if (step > 0 && r.nextInt(5) == 0) {
                path = r.nextInt(3) == 0 ? "songs/b/pack.zip!" : FOLDERS[r.nextInt(FOLDERS.length)];
            }
            long time = step > 0 && r.nextInt(4) == 0 ? rebuild += r.nextInt(2) : 0;
            boolean informed = r.nextInt(5) > 0;
            var task = new SongUpdateTask(path == null ? null : root.resolve(path).toString(), roots.stream().map(name -> root + "/" + name).toArray(String[]::new), time, () -> false);
            boolean completed = db.updateSongDatas(task, informed ? info : null);
            var progress = task.progress();
            String text = dump();
            g.line("update", path == null ? "-" : path, roots.isEmpty() ? "-" : String.join("|", roots), time, informed, "=", completed, progress.phase().name(), progress.found(), progress.total(), progress.processed(), progress.updated(), text);
            user(db, info, reviewed);
        }
        search(db, reviewed);
    }

    /** A database of an older version */
    private void old() throws Exception {
        sql("song.db", "CREATE TABLE song (md5 TEXT NOT NULL, sha256 TEXT NOT NULL, title TEXT, subtitle TEXT, genre TEXT, artist TEXT, subartist TEXT, tag TEXT, path TEXT, folder TEXT, stagefile TEXT, banner TEXT, backbmp TEXT, "
                + "parent TEXT, level INTEGER, difficulty INTEGER, maxbpm INTEGER, minbpm INTEGER, mode INTEGER, judge INTEGER, feature INTEGER, content INTEGER, date INTEGER, favorite INTEGER, notes INTEGER, PRIMARY KEY(sha256))");
        for (int i = 0; i < 6; i++)
            sql("song.db", "INSERT INTO song (md5, sha256, title, path, tag, favorite, level, notes) VALUES ('" + "0".repeat(31) + i + "', '" + "0".repeat(63) + i + "', 'old" + i + "', 'old/" + i % 5 + ".bms', " + (i % 2 == 0 ? "'tag" + i + "'" : "NULL") + ", " + i + ", " + i + ", 10)");
    }

    /** What the player and the background work change between updates */
    private void user(SQLiteSongDatabaseAccessor db, SongInformationAccessor info, boolean reviewed) throws Exception {
        var paths = strings("SELECT path FROM song ORDER BY path");
        if (paths.isEmpty()) return;
        String path = paths.get(r.nextInt(paths.size()));
        var found = db.getSongDatas("path", path);
        g.line("found", path.replace(root.toString(), "$"), "=", found.length);
        // Invalid rows are not returned
        if (found.length == 0) return;
        SongData song = found[0];
        g.line("song", path.replace(root.toString(), "$"), "=", describe(song), song.getSongReview().getTag(), song.getSongReview().getFavorite(), song.getSongReview().getHidden(), song.getSongReview().getLevelreviewText());
        switch (r.nextInt(8)) {
            case 0 -> {
                song.getSongReview().setTag("tag" + r.nextInt(5));
                song.getSongReview().setFavorite(r.nextInt(16));
                g.line("review", path.replace(root.toString(), "$"), song.getSongReview().getTag(), song.getSongReview().getFavorite());
                db.setSongReviews(new SongData[] {song});
            }
            case 1 -> {
                double level = r.nextInt(5) == 0 ? -1 : r.nextInt(130) / 10.0;
                g.line("level", path.replace(root.toString(), "$"), level, "=", db.setSongReviewLevel(song, level), song.getSongReview().getLevelreviewText());
            }
            case 2 -> {
                song.setTitle("changed " + r.nextInt(9));
                song.setFavorite(r.nextInt(4));
                g.line("set", path.replace(root.toString(), "$"), song.getTitle(), song.getFavorite());
                db.setSongDatas(new SongData[] {song});
            }
            case 3 -> {
                sql("song.db", "UPDATE song SET content = content & 7 WHERE " + (r.nextBoolean() ? "1" : "mode = 7"));
                int limit = 1 + r.nextInt(12);
                g.line("check", limit, "=", db.countUncheckedResourceSongs(), db.countMissingResourceSongs(), db.checkUncheckedResources(limit), db.countUncheckedResourceSongs());
            }
            case 4 -> {
                var state = new IRReviewState(song.getSha256(), r.nextInt(3), r.nextInt(16));
                g.line("ir", song.getSha256(), state.lnmode(), state.favorite());
                db.setIRReview("account", state);
                g.line("ir_get", song.getSha256(), 1, "=", favorite(db.getIRReview("account", song.getSha256(), 1)), favorite(db.getIRReview("other", song.getSha256(), 1)));
            }
            case 5 -> sql("song.db", "UPDATE song SET folder = '" + SongUtils.crc32("other", new String[0], ".") + "' WHERE path LIKE '%m.bms'");
            case 6 -> {
                var songs = db.getSongDatas("mode", "7");
                info.getInformation(songs);
                g.line("information", "=", ChartDump.hash(Stream.of(songs).map(s -> s.getSha256() + (s.getInformation() == null ? "-" : s.getInformation().getN() + "/" + s.getInformation().getDensity() + "/" + s.getInformation().getDistribution())).distinct().sorted().collect(Collectors.joining("\n"))),
                        ChartDump.hash(Stream.of(info.getInformations("n > 5")).map(SongInformation::getSha256).sorted().collect(Collectors.joining("\n"))));
            }
            default -> {
                var check = db.getResourceCheck(path);
                g.line("resource", path.replace(root.toString(), "$"), "=", check == null ? "null" : check.getSoundEvents() + "/" + check.getSoundMissingEvents() + "/" + check.getBgaRefs() + "/" + check.getBgaMissing() + "/" + check.toJson());
            }
        }
        g.line("changed", "=", dump());
    }

    private static Object favorite(IRReviewState state) {
        return state == null ? "null" : state.favorite();
    }

    private String describe(SongData song) {
        return ChartDump.hash(String.join("|", song.getTitle(), song.getSubtitle(), song.getGenre(), song.getArtist(), song.getSubartist(), song.getMd5(), song.getSha256(), song.getPath().replace(root.toString(), "$"), song.getStagefile(), song.getBanner(), song.getBackbmp(),
                song.getPreview(), "" + song.getLevel(), "" + song.getDifficulty(), "" + song.getMaxbpm(), "" + song.getMinbpm(), "" + song.getLength(), "" + song.getMode(), "" + song.getJudge(), "" + song.getFeature(), "" + song.getContent(), "" + song.getNotes(),
                "" + song.getCharthash(), "" + song.getTag(), "" + song.getFavorite()));
    }

    private List<String> strings(String sql) throws Exception {
        var values = new ArrayList<String>();
        try (var connection = DriverManager.getConnection("jdbc:sqlite:" + root.resolve("song.db")); var statement = connection.createStatement(); var rows = statement.executeQuery(sql)) {
            while (rows.next()) values.add(rows.getString(1));
        }
        return values;
    }

    /** Charts of a result; which of several places of a chart is returned depends on the row order */
    private static String hashes(SongData[] songs, boolean sorted) {
        var hashes = Stream.of(songs).map(SongData::getSha256);
        return songs.length + ":" + ChartDump.hash((sorted ? hashes.sorted() : hashes).collect(Collectors.joining("|")));
    }

    private void search(SQLiteSongDatabaseAccessor db, boolean reviewed) throws Exception {
        var sha256 = strings("SELECT DISTINCT sha256 FROM song ORDER BY sha256");
        var md5 = strings("SELECT DISTINCT md5 FROM song ORDER BY md5");
        g.line("all", "=", hashes(db.getAllSongDatas(), true));
        for (String text : new String[] {"song", "曲", "%", "a_b", "insane", "artist1", "'", "Song [hyper]"}) g.line("text", encode(text), "=", hashes(db.getSongDatasByText(text), true));
        for (int i = 0; i < 6; i++) {
            var hashes = new ArrayList<String>();
            for (int j = r.nextInt(12); j >= 0 && !sha256.isEmpty(); j--) {
                hashes.add(switch (r.nextInt(6)) {
                    case 0, 1, 2 -> sha256.get(r.nextInt(sha256.size()));
                    case 3, 4 -> md5.get(r.nextInt(md5.size()));
                    default -> new String[] {"xyz", "'", "ab", "0".repeat(64)}[r.nextInt(4)];
                });
            }
            g.line("hashes", hashes.isEmpty() ? "-" : String.join("|", hashes), "=", hashes(db.getSongDatas(hashes.toArray(String[]::new)), false));
        }
        var rules = new String[] {"beatoraja", "lr2", "o'2"};
        var sources = new ArrayList<ScoringSource>();
        for (int i = 0; i < rules.length; i++) {
            String score = "score" + i + ".sqlite", log = "log" + i + ".sqlite";
            sql(score, "CREATE TABLE score (sha256 TEXT, mode INTEGER, clear INTEGER, epg INTEGER, lpg INTEGER, egr INTEGER, lgr INTEGER, notes INTEGER, minbp INTEGER, PRIMARY KEY(sha256, mode))");
            sql(score, "CREATE TABLE native_score (sha256 TEXT, mode INTEGER, native_score INTEGER, native_max_score INTEGER, PRIMARY KEY(sha256, mode))");
            sql(log, "CREATE TABLE scorelog (sha256 TEXT, mode INTEGER, clear INTEGER, oldclear INTEGER, date INTEGER)");
            for (int j = 0; j < 12 && !sha256.isEmpty(); j++) {
                String hash = sha256.get(r.nextInt(sha256.size()));
                int ln = r.nextInt(3);
                sql(score, "INSERT OR REPLACE INTO score VALUES ('" + hash + "', " + ln + ", " + r.nextInt(11) + ", " + r.nextInt(9) + ", " + r.nextInt(9) + ", 1, 2, 20, " + r.nextInt(9) + ")");
                if (r.nextInt(3) == 0) sql(score, "INSERT OR REPLACE INTO native_score VALUES ('" + hash + "', " + ln + ", " + r.nextInt(100) + ", 100)");
                if (r.nextInt(2) == 0) sql(log, "INSERT INTO scorelog VALUES ('" + hash + "', " + ln + ", 5, " + r.nextInt(5) + ", " + r.nextInt(100) + ")");
            }
            sources.add(new ScoringSource(rules[i], root.resolve(score).toString(), root.resolve(log).toString()));
        }
        String info = root.resolve("info.db").toString();
        String[] conditions = {"score.clear > 4", "score.clear IS NULL", "scorelog.oldclear < 3", "favorite > 0", "song.level > 5 AND minbp < 5", "title LIKE '%o%' ORDER BY song.sha256", "song.mode = 7", "nothing"};
        var chosen = new HashMap<String, String>();
        var modes = new HashMap<String, Integer>();
        var choice = new StringBuilder();
        for (String hash : sha256) {
            chosen.put(hash, rules[r.nextInt(3)]);
            if (r.nextInt(3) > 0) modes.put(hash, r.nextInt(3));
            choice.append(hash).append(',').append(chosen.get(hash)).append(',').append(modes.getOrDefault(hash, -1)).append('|');
        }
        g.line("rules", choice.isEmpty() ? "-" : choice.toString());
        for (String condition : conditions)
            for (String database : new String[] {info, null}) {
                var first = sources.get(0);
                g.line("where", encode(condition), database != null, "=", hashes(db.getSongDatas(condition, first.score(), first.scorelog(), database), true),
                        hashes(db.getSongDatasForScoring(condition, first.score(), first.scorelog(), database, r.nextInt(1) + 2), true),
                        hashes(db.getSongDatasForScoring(condition, sources, chosen, modes, database, 1), true),
                        hashes(db.getSongDatasForScoring(condition, sources, chosen, database, 2), true),
                        hashes(db.getSongDatasForScoring(condition, sources, song -> new ScoringTarget(chosen.get(song.getSha256()), (song.getMode() + song.getFeature()) % 3), database, 1), true));
            }
        for (String condition : new String[] {"rule_score > 20", "rule_score * 2 > rule_max_score"})
            g.line("points", encode(condition), "=", hashes(db.getSongDatasForScoring(condition, sources, chosen, info, 2), true));
        for (String title : new String[] {"b", "pack.zip", "songs"})
            g.line("folders", title, "=", Stream.of(db.getFolderDatas("title", title)).map(folder -> folder.getPath().replace(root.toString(), "$") + ":" + (folder.getDate() > RECENT ? "now" : folder.getDate())).sorted().collect(Collectors.joining("|")));
    }

    /** All rows, with folder IDs replaced by the folders, because the IDs depend on the place of the test. */
    private String dump() throws Exception {
        var text = new StringBuilder();
        for (String name : new String[] {"song.db", "info.db", "review.db"}) {
            if (!Files.exists(root.resolve(name))) continue;
            text.append("== ").append(name).append('\n');
            try (var connection = DriverManager.getConnection("jdbc:sqlite:" + root.resolve(name)); var statement = connection.createStatement()) {
                var folders = new TreeSet<String>();
                if (name.equals("song.db"))
                    try (var rows = statement.executeQuery("SELECT path FROM song UNION ALL SELECT path FROM folder")) {
                        while (rows.next()) for (Path path = Path.of(rows.getString(1)); path != null; path = path.getParent()) folders.add(path.toString());
                    }
                var ids = new HashMap<String, String>();
                for (String folder : folders) ids.putIfAbsent(SongUtils.crc32(folder, new String[0], "."), "#" + folder);
                for (String table : new String[] {"folder", "song", "song_resource", "information", "review", "review_migration", "ir_review"}) {
                    var columns = new ArrayList<String>();
                    try (var rows = statement.executeQuery("PRAGMA table_info(" + table + ")")) {
                        while (rows.next()) {
                            columns.add(rows.getString(2));
                            text.append(rows.getString(2)).append(' ').append(rows.getString(3)).append(' ').append(rows.getInt(4)).append(' ').append(rows.getString(5)).append(' ').append(rows.getInt(6)).append(',');
                        }
                    }
                    if (columns.isEmpty()) continue;
                    text.append('\n');
                    var lines = new ArrayList<String>();
                    try (var rows = statement.executeQuery("SELECT * FROM " + table)) {
                        while (rows.next()) {
                            var line = new StringBuilder();
                            for (int i = 0; i < columns.size(); i++) {
                                Object value = rows.getObject(i + 1);
                                if (value instanceof Double d) value = "r" + Double.doubleToRawLongBits(d);
                                if (value instanceof Number n && n.longValue() > RECENT) value = "now";
                                if (value instanceof String s) value = (columns.get(i).equals("folder") || columns.get(i).equals("parent") ? ids.getOrDefault(s, s) : s).replace(root.toString(), "$");
                                line.append(value).append('|');
                            }
                            lines.add(line.toString());
                        }
                    }
                    java.util.Collections.sort(lines);
                    for (String line : lines) text.append(line).append('\n');
                }
            }
        }
        return ChartDump.hash(text.toString());
    }
}
