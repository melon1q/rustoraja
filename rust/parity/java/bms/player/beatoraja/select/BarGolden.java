package bms.player.beatoraja.select;

import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.sql.DriverManager;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Base64;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Random;
import java.util.stream.Collectors;

import bms.player.beatoraja.*;
import bms.player.beatoraja.input.KeyboardQueueTestSupport;
import bms.player.beatoraja.select.bar.*;
import bms.player.beatoraja.song.*;

/** The bars of the select screen: sorting, random folders and walking through a real song database. */
public final class BarGolden {
    private static final String[] TITLES = {"alpha", "Beta", "ALPHA", "曲", "beta [x]", "gamma", "Gamma 2", "10", "9"};

    public static void write(Golden g) {
        // The table of BMS Search is not a part of the comparison: keep it from being downloaded
        System.setProperty("https.proxyHost", "127.0.0.1");
        System.setProperty("https.proxyPort", "1");
        try {
            for (int i = 0; i < 40; i++) sort(g);
            for (int i = 0; i < 400; i++) filter(g);
            for (int i = 0; i < 60; i++) new Walk(g.random, i).run(g);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static ScoreData score(Random r) {
        var score = new ScoreData();
        score.setClear(r.nextInt(11));
        score.setNotes(r.nextInt(5) == 0 ? 0 : 100 + r.nextInt(3) * 50);
        score.setEpg(r.nextInt(50));
        score.setLgr(r.nextInt(50));
        score.setMinbp(r.nextInt(20));
        score.setAvgjudge(r.nextInt(3) == 0 ? Long.MAX_VALUE : r.nextInt(5000));
        score.setDate(r.nextInt(1000));
        return score;
    }

    private static String describe(ScoreData score) {
        return score == null ? "-" : score.getClear() + ":" + score.getNotes() + ":" + score.getEpg() + ":" + score.getLgr() + ":"
                + score.getMinbp() + ":" + score.getAvgjudge() + ":" + score.getDate();
    }

    private static void sort(Golden g) {
        Random r = g.random;
        var bars = new ArrayList<Bar>();
        var specs = new ArrayList<String>();
        // Songs are never listed among folders, and their order would depend on the algorithm
        boolean songs = r.nextInt(5) > 0;
        for (int i = 2 + r.nextInt(12); i > 0; i--) {
            String title = TITLES[r.nextInt(TITLES.length)];
            Bar bar;
            String values = "0:0:0:0";
            int kind = songs ? r.nextInt(10) : 10 + r.nextInt(2);
            if (kind < 10) {
                var song = new SongData();
                song.setTitle(title);
                song.setArtist(TITLES[r.nextInt(TITLES.length)]);
                song.setDifficulty(r.nextInt(4));
                song.setLevel(r.nextInt(4));
                song.setMaxbpm(100 + r.nextInt(4));
                song.setLength(r.nextInt(4));
                if (kind > 1) song.setPath("a.bms");
                values = song.getArtist() + ":" + song.getDifficulty() + ":" + song.getLevel() + ":" + song.getMaxbpm() + ":" + song.getLength();
                bar = new SongBar(song);
                if (r.nextInt(4) > 0) bar.setScore(score(r));
                if (r.nextInt(3) > 0) bar.setRivalScore(score(r));
            } else if (kind == 10) {
                var folder = new FolderData();
                folder.setTitle(title);
                bar = new FolderBar(null, folder, "0");
            } else {
                bar = new ContainerBar(title, new Bar[0]);
            }
            bars.add(bar);
            specs.add(Math.min(Math.max(kind, 1), 12) + "|" + title + "|" + values + "|" + describe(bar.getScore()) + "|" + describe(bar.getRivalScore()));
        }
        for (BarSorter sorter : BarSorter.values()) {
            Bar[] sorted = bars.toArray(Bar[]::new);
            Arrays.sort(sorted, sorter.sorter);
            g.line("bar_sort", sorter, String.join(";", specs), "=", Arrays.stream(sorted).map(bar -> String.valueOf(bars.indexOf(bar))).collect(Collectors.joining(",")));
        }
    }

    private static void filter(Golden g) {
        Random r = g.random;
        String[] keys = {"clear", "playcount", "notes", "epg", "lgr", "minbp", "exscore", "Clear", "date", "trophy", "unknown", "combo", "option", "ems", "lbd"};
        String[] values = {"1", "0", "5", "\">=5\"", "\"<= 3\"", "\"=>2&&<8\"", "\">3 && <=9\"", "\"!=0\"", "\"<>1\"", "\"5\"", "\"\"", "\"<\"", "\">=2&&\"", "\"&&\"", "1.5", "null"};
        var members = new LinkedHashMap<String, String>();
        for (int i = 1 + r.nextInt(3); i > 0; i--) members.put(keys[r.nextInt(keys.length)], values[r.nextInt(values.length)]);
        String json = members.entrySet().stream().map(e -> '"' + e.getKey() + "\":" + e.getValue()).collect(Collectors.joining(",", "{\"filter\":{", "}}"));
        ScoreData score = r.nextInt(5) == 0 ? null : score(r);
        if (score != null) {
            score.setPlaycount(r.nextInt(8));
            score.setClear(r.nextInt(8));
            score.setMinbp(r.nextInt(8));
        }
        boolean result;
        var err = System.err;
        try {
            var folder = new com.fasterxml.jackson.databind.ObjectMapper().readValue(json, ExecutableBar.RandomFolder.class);
            System.setErr(new java.io.PrintStream(java.io.OutputStream.nullOutputStream()));
            result = folder.filter(score);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        } finally {
            System.setErr(err);
        }
        g.line("bar_filter", encode(json), describe(score), score == null ? 0 : score.getPlaycount(), "=", result);
    }

    private static String encode(String text) {
        return Base64.getUrlEncoder().withoutPadding().encodeToString(text.getBytes(StandardCharsets.UTF_8));
    }

    private static final class Select extends MusicSelector {
        private Select() { super(null, false); }
        @Override public BarRenderer getBarRender() { return renderer; }
        @Override public void selectedBarMoved() { }
        @Override public ScoreDataProperty getScoreDataProperty() { return property; }
        BarRenderer renderer;
        ScoreDataProperty property;
    }

    /** One walk through the folders of a random library */
    private static final class Walk {
        private final Random r;
        private final Path dir = Files.createTempDirectory("bar-golden-");
        private final List<String> songSql = new ArrayList<>(), scoreSql = new ArrayList<>(), logSql = new ArrayList<>();
        private final List<String> operations = new ArrayList<>();
        private final Map<String, String> files = new LinkedHashMap<>();
        private final StringBuilder result = new StringBuilder();
        private final List<String> hashes = new ArrayList<>();
        private final PlayerConfig player = new PlayerConfig();
        private final Select select = KeyboardQueueTestSupport.allocate(Select.class);
        private BarManager manager;
        private final boolean showMissing, randomSelect;

        Walk(Random r, int index) throws Exception {
            this.r = r;
            showMissing = r.nextBoolean();
            randomSelect = r.nextInt(3) > 0;
        }

        private static String quote(Object value) {
            return value instanceof String text ? "'" + text.replace("'", "''") + "'" : String.valueOf(value);
        }

        private static String insert(String table, String columns, Object... values) {
            return "INSERT OR REPLACE INTO " + table + "(" + columns + ") VALUES(" + Arrays.stream(values).map(Walk::quote).collect(Collectors.joining(",")) + ")";
        }

        private void library() {
            String rootpath = java.nio.file.Paths.get(".").toAbsolutePath().toString();
            int packs = 1 + r.nextInt(3), number = 0;
            for (int p = 0; p < packs; p++) {
                String pack = "lib/pack" + p;
                String packCrc = SongUtils.crc32(pack, new String[0], rootpath);
                songSql.add(insert("folder", "title,path,parent,date,max,adddate", "Pack " + p, pack + "/", "e2977170", 1, 0, p));
                for (int s = r.nextInt(5); s >= 0; s--) {
                    String song = pack + "/song" + s;
                    String songCrc = SongUtils.crc32(song, new String[0], rootpath);
                    songSql.add(insert("folder", "title,path,parent,date,max,adddate", "Song " + s, song + "/", packCrc, 1, 0, 1));
                    for (int c = r.nextInt(4); c >= 0; c--) {
                        String sha = String.format("%064x", ++number), md5 = String.format("%032x", number);
                        hashes.add(sha);
                        songSql.add(insert("song", "md5,sha256,title,subtitle,genre,artist,subartist,tag,path,folder,stagefile,banner,backbmp,preview,parent,level,difficulty,maxbpm,minbpm,length,mode,judge,feature,content,date,favorite,adddate,notes,charthash",
                                md5, sha, TITLES[r.nextInt(TITLES.length)], r.nextBoolean() ? "" : "[" + c + "]", "", TITLES[r.nextInt(TITLES.length)], "", "",
                                song + "/" + c + ".bms", songCrc, "", "", "", "", packCrc, r.nextInt(12), r.nextInt(5), 150, 100 + r.nextInt(2) * 50, 1000,
                                new int[] {7, 7, 7, 14, 5, 9}[r.nextInt(6)], 100, r.nextInt(8), 0, 1, r.nextInt(6) == 0 ? 1 << r.nextInt(4) : 0, 1, r.nextInt(3000), ""));
                        if (r.nextInt(3) > 0) {
                            scoreSql.add(insert("score", "sha256,mode,clear,epg,lpg,egr,lgr,notes,combo,minbp,avgjudge,playcount,clearcount,date,option,seed,random,state,trophy,ghost,scorehash",
                                    sha, 0, r.nextInt(11), r.nextInt(200), 5, r.nextInt(50), 3, 300, 10, r.nextInt(50), r.nextInt(3000), r.nextInt(20), 1, 1000 + number, 0, 0, 0, 0, "", "", ""));
                            logSql.add(insert("scorelog", "sha256,mode,clear,oldclear,score,oldscore,combo,oldcombo,minbp,oldminbp,date", sha, 0, 5, r.nextInt(6), 100, r.nextInt(200), 1, 1, 1, 1, 1000 + number));
                        }
                    }
                }
            }
        }

        private String chart(int index) {
            String missing = "f".repeat(64);
            String sha = r.nextInt(5) == 0 ? missing : hashes.get(r.nextInt(hashes.size()));
            String hash = r.nextInt(3) == 0 && sha != missing ? "\"md5\":\"" + sha.substring(32) + "\"" : "\"sha256\":\"" + sha + "\"";
            return "{\"class\":\"bms.player.beatoraja.song.SongData\"," + hash + ",\"title\":\"entry" + index + "\",\"url\":\"http://example.com/" + index + "\"}";
        }

        private String charts() {
            return java.util.stream.IntStream.range(0, 1 + r.nextInt(5)).mapToObj(this::chart).collect(Collectors.joining(",", "[", "]"));
        }

        private String course(String name) {
            return "{\"name\":\"" + name + "\",\"hash\":" + charts() + ",\"constraint\":[],\"trophy\":[],\"release\":true}";
        }

        private void files() throws Exception {
            for (int t = r.nextInt(3); t > 0; t--) {
                String url = "http://example.com/table" + t;
                String folders = "[{\"name\":\"lv1\",\"songs\":" + charts() + "},{\"name\":\"lv2\",\"songs\":" + charts() + "}]";
                files.put("table/t" + t + ".json", "{\"url\":\"" + url + "\",\"name\":\"Table " + t + "\",\"tag\":\"t\",\"folder\":" + folders + ",\"course\":[" + course("dan" + t) + "]}");
            }
            if (r.nextBoolean()) files.put("table/default.json", "{\"url\":\"http://example.com/local\",\"name\":\"Local\",\"tag\":\"t\",\"folder\":[{\"name\":\"l\",\"songs\":" + charts() + "}],\"course\":[]}");
            if (r.nextBoolean()) files.put("course/c.json", "[" + course("course A") + "," + course("course B") + "]");
            if (r.nextBoolean()) files.put("favorite/f.json", course("my favorite"));
            if (r.nextInt(6) > 0) files.put("folder/default.json", Files.readString(Path.of("../../folder/default.json")));
            if (r.nextInt(6) > 0) files.put("random/default.json", Files.readString(Path.of("../../random/default.json")));
        }

        private void execute(Path database, List<String> statements) throws Exception {
            try (var connection = DriverManager.getConnection("jdbc:sqlite:" + database); var statement = connection.createStatement()) {
                connection.setAutoCommit(false);
                for (String sql : statements) statement.executeUpdate(sql);
                connection.commit();
            }
        }

        private void setup() throws Exception {
            String songs = dir.resolve("songs.db").toString();
            var database = new SQLiteSongDatabaseAccessor(songs, new String[0], dir.resolve("reviews.db").toString());
            Files.createDirectories(dir.resolve("player/test"));
            var config = new Config();
            config.setPlayerpath(dir.resolve("player").toString());
            config.setPlayername("test");
            config.setTablepath(dir.resolve("table").toString());
            config.setTableURL(new String[] {"http://example.com/table2", "http://example.com/table1"});
            config.setShowNoSongExistingBar(showMissing);
            config.setMaxSearchBarCount(2);
            player.setRandomSelect(randomSelect);
            var data = new PlayDataAccessor(config);
            execute(Path.of(songs), songSql);
            execute(dir.resolve("player/test/score.db"), scoreSql);
            execute(dir.resolve("player/test/scorelog.db"), logSql);
            for (var file : files.entrySet()) {
                // Everything but the tables is read from the working directory
                Path path = file.getKey().startsWith("table/") ? dir.resolve(file.getKey()) : Path.of(file.getKey());
                Files.createDirectories(path.getParent());
                Files.writeString(path, file.getValue());
            }
            var main = KeyboardQueueTestSupport.allocate(MainController.class);
            set(main, MainController.class, "player", player);
            set(main, MainController.class, "songdb", database);
            set(main, MainController.class, "playdata", data);
            set(main, MainController.class, "ir", new MainController.IRStatus[0]);
            var resource = KeyboardQueueTestSupport.allocate(PlayerResource.class);
            set(resource, PlayerResource.class, "config", config);
            set(resource, PlayerResource.class, "pconfig", player);
            set(select, MainState.class, "main", main);
            set(select, MainState.class, "resource", resource);
            set(select, MusicSelector.class, "songdb", database);
            set(select, MusicSelector.class, "scorecache", new PrimaryScoreDataCache(data, player));
            select.renderer = KeyboardQueueTestSupport.allocate(BarRenderer.class);
            select.property = new ScoreDataProperty();
            manager = new BarManager(select);
            set(select, MusicSelector.class, "manager", manager);
            manager.suspendLoading();
            var err = System.err;
            System.setErr(new java.io.PrintStream(java.io.OutputStream.nullOutputStream()));
            try {
                manager.init();
            } finally {
                System.setErr(err);
            }
        }

        private void dump(String operation, boolean opened) {
            operations.add(operation);
            result.append(operation).append(' ').append(opened).append(' ').append(manager.getDirectoryString()).append(' ').append(manager.selectedindex)
                    .append(' ').append(player.getModeFilter()).append(' ').append(player.getDifficultyFilter()).append('\n');
            if (manager.currentsongs == null) return;
            for (Bar bar : manager.currentsongs) {
                result.append("  ").append(bar.getClass().getSimpleName()).append(' ').append(bar.getTitle()).append(' ').append(bar.getLamp(true));
                if (bar instanceof SongBar song) {
                    result.append(' ').append(song.existsSong()).append(' ').append(song.getSongData().getSha256()).append(' ').append(song.getSongData().getUrl());
                } else if (bar instanceof GradeBar grade) {
                    result.append(' ').append(grade.existsAllSongs());
                    for (SongData song : grade.getSongDatas()) result.append(' ').append(song.getTitle());
                }
                result.append('\n');
            }
        }

        private void operate() {
            Bar selected = manager.getSelected();
            switch (r.nextInt(13)) {
                case 0, 1, 2, 3, 4 -> {
                    var directories = new ArrayList<Integer>();
                    for (int i = 0; i < manager.currentsongs.length; i++) if (manager.currentsongs[i] instanceof DirectoryBar) directories.add(i);
                    if (directories.isEmpty()) return;
                    int index = directories.get(r.nextInt(directories.size()));
                    // The folders of the last days depend on the time of recording
                    if (manager.currentsongs[index].getTitle().endsWith("UPDATE")) return;
                    manager.selectedindex = index;
                    dump("open " + index, manager.updateBar((DirectoryBar) manager.currentsongs[index]));
                }
                case 5, 6 -> {
                    var directories = manager.getDirectory();
                    if (directories.size > 0) dump("close", manager.updateBar(directories.size > 1 ? directories.get(directories.size - 2) : null));
                }
                case 7 -> {
                    String text = new String[] {"alp", "beta", "曲", "zzz", "9"}[r.nextInt(5)];
                    var bar = new SearchWordBar(select, text);
                    boolean found = bar.getChildren().length > 0;
                    if (found) {
                        manager.addSearch(bar);
                        manager.updateBar(null);
                        manager.setSelected(bar);
                    }
                    dump("search " + text, found);
                }
                case 8 -> {
                    int index = r.nextInt(ModeFilter.values().length);
                    player.setModeFilter(ModeFilter.values()[index]);
                    dump("mode " + index, manager.updateBar());
                }
                case 9 -> {
                    int index = r.nextInt(DifficultyFilter.values().length);
                    player.setDifficultyFilter(DifficultyFilter.values()[index]);
                    dump("difficulty " + index, manager.updateBar());
                }
                case 10 -> {
                    BarSorter sorter = BarSorter.values()[r.nextInt(BarSorter.values().length)];
                    player.setSortid(sorter.name());
                    dump("sort " + sorter, manager.updateBar());
                }
                case 11 -> {
                    int index = r.nextInt(manager.currentsongs.length);
                    manager.selectedindex = index;
                    if (r.nextBoolean()) {
                        manager.move(false);
                        dump("previous " + index, true);
                    } else {
                        manager.move(true);
                        dump("next " + index, true);
                    }
                }
                default -> {
                    if (selected instanceof DirectoryBar directory) {
                        directory.updateFolderStatus();
                        dump("status", true);
                        result.append(Arrays.toString(directory.getLamps())).append(Arrays.toString(directory.getRanks())).append('\n');
                    }
                }
            }
        }

        void run(Golden g) throws Exception {
            library();
            files();
            try {
                setup();
                dump("top", manager.updateBar());
                for (int i = 0; i < 25; i++) operate();
            } finally {
                TestFiles.deleteTree(dir);
                for (String name : new String[] {"course", "favorite", "folder", "random"}) if (Files.exists(Path.of(name))) TestFiles.deleteTree(Path.of(name));
            }
            var json = new StringBuilder("{\"missing\":" + showMissing + ",\"random\":" + randomSelect);
            json.append(",\"song\":").append(array(songSql)).append(",\"score\":").append(array(scoreSql)).append(",\"log\":").append(array(logSql));
            json.append(",\"files\":{").append(files.entrySet().stream().filter(e -> !e.getValue().equals("")).map(e -> string(e.getKey()) + ":" + string(e.getValue())).collect(Collectors.joining(",")));
            json.append("},\"operations\":").append(array(operations)).append("}");
            g.line("bar_walk", compress(json.toString()), "=", ChartDump.hash(result.toString()));
        }

        private static String compress(String text) {
            try {
                var bytes = new java.io.ByteArrayOutputStream();
                try (var gzip = new java.util.zip.GZIPOutputStream(bytes)) {
                    gzip.write(text.getBytes(StandardCharsets.UTF_8));
                }
                return Base64.getUrlEncoder().withoutPadding().encodeToString(bytes.toByteArray());
            } catch (java.io.IOException e) {
                throw new java.io.UncheckedIOException(e);
            }
        }

        private static String array(List<String> texts) {
            return texts.stream().map(Walk::string).collect(Collectors.joining(",", "[", "]"));
        }

        private static String string(String text) {
            try {
                return new com.fasterxml.jackson.databind.ObjectMapper().writeValueAsString(text);
            } catch (com.fasterxml.jackson.core.JsonProcessingException e) {
                throw new IllegalStateException(e);
            }
        }

        private static void set(Object object, Class<?> type, String field, Object value) throws Exception {
            KeyboardQueueTestSupport.set(object, type, field, value);
        }
    }
}
