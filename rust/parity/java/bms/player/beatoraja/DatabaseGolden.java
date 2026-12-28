package bms.player.beatoraja;

import java.nio.file.Files;
import java.nio.file.Path;
import java.sql.Connection;
import java.sql.DriverManager;
import java.sql.SQLException;
import java.time.ZoneId;
import java.util.ArrayList;
import java.util.List;
import java.util.Random;
import java.util.zip.GZIPInputStream;

import bms.model.BMSModel;
import bms.model.Mode;
import bms.player.beatoraja.CourseData.CourseDataConstraint;
import bms.player.beatoraja.PlayDataAccessor.ScoreAttempt;
import bms.player.beatoraja.PlayDataAccessor.ScoreOutcome;
import bms.player.beatoraja.input.BMSPlayerInputDevice;
import bms.player.beatoraja.input.KeyInputLog;
import bms.player.beatoraja.play.BMSPlayerRule;
import bms.player.beatoraja.play.JudgeAlgorithm;
import bms.player.beatoraja.play.SecondaryScoringRule;
import bms.player.beatoraja.song.SongData;

/** The score databases and replay files that plays leave behind. Current times are written as "now". */
public final class DatabaseGolden {
    private static final long RECENT = 1_600_000_000L;
    private static final String[] TABLES = {"info", "player", "keypress", "score", "scorelog", "scoredatalog", "native_score", "score_store_migration"};

    private DatabaseGolden() {
    }

    public static void write(Golden g) {
        try {
            for (int run = 0; run < 12; run++) profile(g, run);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static void profile(Golden g, int run) throws Exception {
        Random r = g.random;
        Path root = Files.createTempDirectory("database-golden");
        try {
            Path profile = Files.createDirectory(root.resolve("p"));
            g.line("new");
            if (run % 3 == 0) old(g, profile);
            var config = new Config();
            config.setPlayerpath(root.toString());
            config.setPlayername("p");
            var data = new PlayDataAccessor(config);
            g.line("open", "=", dump(profile));
            var models = new BMSModel[4];
            for (int i = 0; i < 12; i++) {
                // The first two charts of a run stay, so that their scores improve
                int slot = i < 4 ? i : 2 + r.nextInt(2);
                var chart = SampleChart.playable(r, Mode.BEAT_7K, 1, 0.03);
                models[slot] = chart.decode();
                chart.write(g);
                g.line("model", slot, r.nextInt(5));
                if (i < 3) continue;
                for (int j = 0; j < 8; j++) step(g, r, data, profile, models);
            }
            // Reads the files again
            data = new PlayDataAccessor(config);
            g.line("open", "=", dump(profile));
            for (int j = 0; j < 8; j++) step(g, r, data, profile, models);
        } finally {
            TestFiles.deleteTree(root);
        }
    }

    /** Databases of an old version, with the primary key and the columns of that time. */
    private static void old(Golden g, Path profile) throws SQLException {
        String hash = "a".repeat(64);
        String[] statements = {
            "score.db", "CREATE TABLE score (sha256 TEXT NOT NULL, mode INTEGER, clear INTEGER, epg INTEGER, lpg INTEGER, notes INTEGER, combo INTEGER, minbp INTEGER, date INTEGER, PRIMARY KEY(sha256, mode))",
            "score.db", "INSERT INTO score VALUES ('" + hash + "', 0, 4, 10, 5, 100, 12, 3, 77)",
            "score.db", "CREATE TABLE player (date INTEGER, playcount INTEGER, clear INTEGER, PRIMARY KEY(date))",
            "score.db", "INSERT INTO player VALUES (86400, 10, 5)",
            "scorelog.db", "CREATE TABLE scorelog (sha256 TEXT PRIMARY KEY NOT NULL, mode INTEGER, clear INTEGER, oldclear INTEGER, score INTEGER, oldscore INTEGER, date INTEGER)",
            "scorelog.db", "INSERT INTO scorelog VALUES ('" + hash + "', 0, 4, 1, 20, 10, 77)",
            "scoredatalog.db", "CREATE TABLE scoredatalog (sha256 TEXT PRIMARY KEY NOT NULL, mode INTEGER, clear INTEGER, epg INTEGER, date INTEGER)",
            "scoredatalog.db", "INSERT INTO scoredatalog VALUES ('" + hash + "', 0, 4, 10, 77)",
        };
        for (int i = 0; i < statements.length; i += 2) sql(g, profile, statements[i], statements[i + 1]);
        sql(g, profile, "score-lunaticrave2.db", """
                CREATE TABLE play_history (id INTEGER PRIMARY KEY, sha256 TEXT, mode INTEGER, outcome TEXT, played_at INTEGER, best_eligible INTEGER, notes INTEGER, \
                passed INTEGER, exscore INTEGER, combo INTEGER, minbp INTEGER, clear INTEGER, gauge INTEGER, gauge_value REAL, epg INTEGER, lpg INTEGER, egr INTEGER, \
                lgr INTEGER, egd INTEGER, lgd INTEGER, ebd INTEGER, lbd INTEGER, epr INTEGER, lpr INTEGER, ems INTEGER, lms INTEGER)""");
        Random r = g.random;
        for (int i = 0; i < 20; i++) {
            var values = new StringBuilder(i + ", '" + String.valueOf(r.nextInt(3)).repeat(64) + "', " + r.nextInt(2) + ", '" + ScoreOutcome.values()[r.nextInt(5)] + "', " + (1000 + r.nextInt(50)) + ", " + r.nextInt(2)
                    + ", 250, " + r.nextInt(250) + ", 0, " + r.nextInt(250) + ", " + r.nextInt(50) + ", " + r.nextInt(11) + ", 2, " + r.nextInt(100) + ".5");
            for (int j = 0; j < 12; j++) values.append(", ").append(r.nextInt(8) == 0 ? "NULL" : r.nextInt(40));
            sql(g, profile, "score-lunaticrave2.db", "INSERT INTO play_history VALUES (" + values + ")");
        }
    }

    private static void sql(Golden g, Path profile, String file, String sql) throws SQLException {
        try (var connection = DriverManager.getConnection("jdbc:sqlite:" + profile.resolve(file)); var statement = connection.createStatement()) {
            statement.executeUpdate(sql);
        }
        g.line("sql", file, java.util.Base64.getUrlEncoder().withoutPadding().encodeToString(sql.getBytes()));
    }

    private static ScoreData score(Golden g, String hash) {
        Random r = g.random;
        var score = new ScoreData(Mode.BEAT_7K);
        score.setSha256(hash);
        int[] counts = new int[12];
        for (int i = 0; i < 12; i++) {
            counts[i] = r.nextInt(i < 4 ? 60 : 5);
            score.addJudgeCount(i / 2, i % 2 == 0, counts[i]);
        }
        score.setClear(r.nextInt(11));
        score.setCombo(r.nextInt(250));
        score.setNotes(r.nextInt(4) == 0 ? 0 : 250);
        score.setPassnotes(r.nextInt(250));
        score.setMinbp(r.nextInt(40));
        score.setAvgjudge(r.nextInt(50_000));
        score.setTotalDuration(r.nextInt(1_000_000));
        if (r.nextBoolean()) score.setPlaytime(r.nextInt(100_000));
        score.setOption(r.nextInt(400) - 5);
        score.setSeed(r.nextInt(5) == 0 ? -1 : r.nextInt(65536));
        score.setRandom(r.nextInt(10));
        score.setAssist(r.nextInt(3));
        score.setGauge(r.nextInt(8) - 1);
        score.setState(r.nextInt(3));
        if (r.nextInt(3) == 0) {
            score.setNativeScore(r.nextInt(200_000));
            score.setNativeMaxScore(200_000);
        }
        var device = r.nextInt(4) == 0 ? null : BMSPlayerInputDevice.Type.values()[r.nextInt(3)];
        var algorithm = r.nextInt(4) == 0 ? null : JudgeAlgorithm.values()[r.nextInt(JudgeAlgorithm.values().length)];
        var rule = r.nextInt(4) == 0 ? null : BMSPlayerRule.values()[r.nextInt(BMSPlayerRule.values().length)];
        String skin = r.nextInt(3) == 0 ? null : "skin/a" + r.nextInt(3) + ".json";
        String ghost = r.nextInt(3) == 0 ? null : "H4sI" + r.nextInt(100);
        String replay = r.nextInt(3) == 0 ? null : "replaylog/2024-01/" + r.nextInt(100) + ".brd";
        score.setDeviceType(device);
        score.setJudgeAlgorithm(algorithm);
        score.setRule(rule);
        score.setSkin(skin);
        score.setGhost(ghost);
        score.setReplayFile(replay);
        g.line("score", hash, counts, score.getClear(), score.getCombo(), score.getNotes(), score.getPassnotes(), score.getMinbp(), score.getAvgjudge(),
                score.getTotalDuration(), score.getPlaytime(), score.getOption(), score.getSeed(), score.getRandom(), score.getAssist(), score.getGauge(), score.getState(),
                score.getNativeScore(), score.getNativeMaxScore(), device == null ? "null" : device.name(), algorithm == null ? "null" : algorithm.name(),
                rule == null ? "null" : rule.name(), skin == null ? "null" : skin, ghost == null ? "null" : ghost, replay == null ? "null" : replay);
        return score;
    }

    private static String text(ScoreData s) {
        if (s == null) return "null";
        boolean now = s.getDate() > RECENT;
        String text = s.getSha256() + "|" + s.getMode() + "|" + s.getClear() + "|" + s.getExscore() + "|" + s.getEpg() + "|" + s.getLms() + "|" + s.getNotes() + "|" + s.getCombo() + "|" + s.getMinbp()
                + "|" + s.getAvgjudge() + "|" + s.getPlaycount() + "|" + s.getClearcount() + "|" + s.getTrophy() + "|" + (s.getGhost() == null ? "" : s.getGhost()) + "|" + s.getOption() + "|" + s.getSeed()
                + "|" + s.getRandom() + "|" + s.getState() + "|" + (now ? "now" : s.getDate() + s.getScorehash()) + "|" + s.getNativeScore() + "|" + s.getNativeMaxScore()
                + "|" + (s.getRule() == null ? "" : s.getRule().name()) + "|" + s.getPlaymode().name();
        return ChartDump.hash(text);
    }

    private static CourseDataConstraint[] constraint(Random r) {
        var constraint = new CourseDataConstraint[r.nextInt(4)];
        for (int i = 0; i < constraint.length; i++) constraint[i] = CourseDataConstraint.values()[r.nextInt(CourseDataConstraint.values().length)];
        return constraint;
    }

    private static int[] ordinals(CourseDataConstraint[] constraint) {
        return java.util.Arrays.stream(constraint).mapToInt(Enum::ordinal).toArray();
    }

    private static ReplayData replay(Random r) {
        var replay = new ReplayData();
        replay.keylog = new KeyInputLog[r.nextInt(3) == 0 ? 0 : 1 + r.nextInt(5)];
        for (int i = 0; i < replay.keylog.length; i++) replay.keylog[i] = new KeyInputLog(r.nextInt(10_000_000), r.nextInt(8), r.nextBoolean());
        replay.gauge = r.nextInt(6);
        replay.date = 1_000_000_000L + r.nextInt(100_000_000);
        return replay;
    }

    private static String logs(ReplayData replay) {
        var text = new StringBuilder();
        for (var log : replay.keylog) text.append(log.getTime()).append(':').append(log.getKeycode()).append(':').append(log.isPressed() ? 1 : 0).append(',');
        return text.isEmpty() ? "-" : text.toString();
    }

    private static void step(Golden g, Random r, PlayDataAccessor data, Path profile, BMSModel[] models) throws Exception {
        int slot = r.nextInt(models.length);
        var model = models[slot];
        int lnmode = r.nextInt(3), index = r.nextInt(3), option = r.nextInt(3);
        switch (r.nextInt(12)) {
            case 0, 1, 2 -> {
                var score = score(g, "");
                boolean update = r.nextInt(4) > 0;
                boolean judged = r.nextBoolean();
                // Judged notes decide the play time
                for (var line : model.getAllTimeLines())
                    for (int lane = 0; lane < 8; lane++) if (line.getNote(lane) != null) line.getNote(lane).setState(judged && line.getMicroTime() < 1_200_000 ? 1 : 0);
                g.line("write", slot, lnmode, update, judged, "=", data.writeScoreData(score, model, lnmode, update), text(score), dump(profile));
            }
            case 3 -> {
                var constraint = constraint(r);
                var score = score(g, "");
                boolean update = r.nextInt(4) > 0;
                g.line("course", lnmode, option, ordinals(constraint), update, "=", data.writeScoreData(score, models, lnmode, option, constraint, update), text(score),
                        text(data.readScoreData(models, lnmode, option, constraint)), dump(profile));
            }
            case 4, 5, 6 -> {
                String hash = r.nextInt(3) == 0 ? "2".repeat(64) : model.getSHA256();
                var score = score(g, hash);
                var counts = new ArrayList<Integer>();
                for (int i = 0; i < 12; i++) counts.add(r.nextInt(40));
                var outcome = ScoreOutcome.values()[r.nextInt(3) == 0 ? r.nextInt(5) : 0];
                var clear = ClearType.values()[r.nextInt(11)];
                boolean metadata = r.nextInt(3) > 0, allowed = r.nextInt(5) > 0;
                var attempt = new ScoreAttempt(hash, lnmode, outcome, 250, r.nextInt(250), r.nextInt(250), r.nextInt(50), clear, r.nextInt(6), r.nextInt(400) / 4f, counts,
                        r.nextBoolean() ? -1 : r.nextInt(300_000), 300_000);
                if (metadata) attempt = attempt.withMetadata(score);
                var rule = SecondaryScoringRule.values()[r.nextInt(3)];
                g.line("attempt", rule.id(), outcome.name(), attempt.passed(), attempt.combo(), attempt.minbp(), clear.id, attempt.gauge(), attempt.gaugeValue(),
                        counts.stream().mapToInt(i -> i).toArray(), attempt.nativeScore(), lnmode, metadata, allowed, "=",
                        attempt.exscore(), text(attempt.toScoreData(null == attempt.metadata() ? Mode.BEAT_7K : null)), data.writeRuleAttempt(rule, attempt, allowed), text(data.readRuleBest(rule, hash, lnmode)), dump(profile));
            }
            case 7 -> {
                var rule = SecondaryScoringRule.values()[r.nextInt(SecondaryScoringRule.values().length)];
                g.line("rule_best", rule.id(), slot, lnmode, "=", text(data.readRuleBest(rule, model.getSHA256(), lnmode)), text(data.readLunaticRave2Best("1".repeat(64), 0)), dump(profile));
            }
            case 8 -> {
                var counts = new ArrayList<ScoreDatabaseAccessor.KeyPressCount>();
                var list = new int[r.nextInt(5) * 3];
                for (int i = 0; i < list.length; i += 3) {
                    list[i] = r.nextInt(2);
                    list[i + 1] = r.nextInt(8);
                    list[i + 2] = r.nextInt(100);
                    counts.add(new ScoreDatabaseAccessor.KeyPressCount(list[i], list[i + 1], list[i + 2]));
                }
                data.addKeyPressCounts(counts);
                g.line("key_press", list, "=", dump(profile), presses(data.readKeyPressCounts(false)), presses(data.readKeyPressCounts(true)));
            }
            case 9 -> {
                var today = data.readTodayPlayerData();
                var all = data.readPlayerData();
                g.line("player", "=", today.getPlaycount(), today.getClear(), today.getEpg(), today.getLms(), today.getPlaytime(), all.getPlaycount(), all.getEpg(), all.getPlaytime(),
                        data.readScoreDatas("clear > 3").size(), data.readScoreDatas("no such column = 1") == null);
                // Scores written before and after a second ends must not be ordered by the clock.
                try (var connection = DriverManager.getConnection("jdbc:sqlite:" + profile.resolve("score.db"));
                        var statement = connection.createStatement()) {
                    statement.executeUpdate("UPDATE score SET date = " + (RECENT + 1) + " WHERE date > " + RECENT);
                }
                g.line("last_mode", slot, lnmode, "=", data.getLastPlayedLnMode(model.getSHA256(), lnmode));
                var songs = new SongData[models.length + 1];
                for (int i = 0; i < songs.length; i++) {
                    songs[i] = new SongData();
                    songs[i].setSha256(i < models.length ? models[i].getSHA256() : "x'y");
                    if (i < models.length && models[i].containsUndefinedLongNote()) songs[i].setFeature(SongData.FEATURE_UNDEFINEDLN);
                }
                var found = new StringBuilder();
                data.readScoreDatas((song, score) -> found.append(song.getSha256()).append(text(score)), songs, lnmode);
                g.line("scores", lnmode, "=", ChartDump.hash(found.toString()));
            }
            case 10 -> {
                var replay = replay(r);
                var logs = logs(replay);
                g.line("replay", slot, lnmode, index, replay.gauge, logs, "=", data.wrireReplayData(replay, model, lnmode, index), files(profile.resolve("replay")));
                boolean delete = r.nextInt(4) == 0;
                if (delete) data.deleteReplayData(model, lnmode, index);
                var read = data.readReplayData(models[index], option, index);
                g.line("read_replay", slot, lnmode, index, option, delete, "=", data.existsReplayData(models[index], option, index), read == null ? "null" : logs(read), files(profile.resolve("replay")));
                replay = replay(r);
                logs = logs(replay);
                String zone = List.of("UTC", "+09:00", "-05:30").get(r.nextInt(3));
                long date = 1_000_000_000L + r.nextInt(3) * 40_000;
                replay.date = date;
                g.line("replay_log", replay.gauge, logs, date, zone, "=", data.writeReplayLog(replay, ZoneId.of(zone)), files(profile.resolve("replaylog")));
            }
            default -> {
                var constraint = constraint(r);
                var replays = new ReplayData[r.nextInt(3)];
                var logs = new StringBuilder();
                for (int i = 0; i < replays.length; i++) {
                    replays[i] = replay(r);
                    logs.append(logs(replays[i])).append(';');
                }
                g.line("course_replay", lnmode, index, ordinals(constraint), logs.isEmpty() ? "none" : logs, "=", data.wrireReplayData(replays, models, lnmode, index, constraint),
                        files(profile.resolve("replay")));
                var read = data.readReplayData(models, lnmode, index, constraint);
                g.line("read_course_replay", lnmode, index, ordinals(constraint), "=", data.existsReplayData(models, lnmode, index, constraint), read == null ? -1 : read.length);
            }
        }
    }

    private static String presses(List<ScoreDatabaseAccessor.KeyPressCount> counts) {
        var text = new StringBuilder("|");
        for (var count : counts) text.append(count.side()).append(':').append(count.offset()).append(':').append(count.count()).append(';');
        return text.toString();
    }

    /** The names of the files in the directory and the sizes of their contents. */
    private static String files(Path directory) throws Exception {
        if (!Files.exists(directory)) return "none";
        var text = new StringBuilder();
        try (var files = Files.walk(directory)) {
            for (Path file : files.filter(Files::isRegularFile).sorted(java.util.Comparator.comparing(Path::toString)).toList()) {
                String json;
                try (var in = new GZIPInputStream(Files.newInputStream(file))) {
                    json = new String(in.readAllBytes(), java.nio.charset.StandardCharsets.UTF_8);
                }
                text.append(directory.relativize(file).toString().replace('\\', '/')).append(' ').append(json.contains("\"keyinput\"")).append('\n');
            }
        }
        return ChartDump.hash(text.toString());
    }

    /** All columns and rows of the databases in the directory. */
    private static String dump(Path profile) throws Exception {
        var text = new StringBuilder();
        List<Path> databases;
        try (var files = Files.list(profile)) {
            databases = files.filter(file -> file.toString().endsWith(".db")).sorted().toList();
        }
        for (Path database : databases) {
            text.append("== ").append(database.getFileName()).append('\n');
            try (var connection = DriverManager.getConnection("jdbc:sqlite:" + database)) {
                for (String table : TABLES) dump(text, connection, table);
            }
        }
        return ChartDump.hash(text.toString());
    }

    private static void dump(StringBuilder text, Connection connection, String table) throws SQLException {
        try (var statement = connection.createStatement()) {
            var columns = new ArrayList<String>();
            try (var rows = statement.executeQuery("PRAGMA table_info(" + table + ")")) {
                while (rows.next()) {
                    columns.add(rows.getString(2));
                    text.append(rows.getString(2)).append(' ').append(rows.getString(3)).append(' ').append(rows.getInt(4)).append(' ').append(rows.getString(5)).append(' ').append(rows.getInt(6)).append(',');
                }
            }
            if (columns.isEmpty()) return;
            text.append('\n');
            int date = columns.indexOf("date");
            try (var rows = statement.executeQuery("SELECT * FROM " + table + " ORDER BY rowid")) {
                while (rows.next()) {
                    boolean now = date >= 0 && rows.getLong(date + 1) > RECENT;
                    for (int i = 0; i < columns.size(); i++) {
                        Object value = rows.getObject(i + 1);
                        if (now && (i == date || columns.get(i).equals("scorehash"))) value = "now";
                        if (value instanceof Double d) value = "r" + Double.doubleToRawLongBits(d);
                        text.append(value).append('|');
                    }
                    text.append('\n');
                }
            }
        }
    }
}
