package bms.player.beatoraja;

import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Map;
import java.util.Random;

import com.badlogic.gdx.utils.Json;
import com.badlogic.gdx.utils.JsonValue;
import com.badlogic.gdx.utils.JsonWriter.OutputType;

import bms.model.Mode;
import bms.player.beatoraja.input.BMSPlayerInputDevice;
import bms.player.beatoraja.input.KeyInputLog;
import bms.player.beatoraja.input.controller.ControllerBackend;
import bms.player.beatoraja.pattern.KeyModeConvert;
import bms.player.beatoraja.pattern.PatternModifyLog;
import bms.player.beatoraja.song.ResourceCheck;
import bms.player.beatoraja.song.SongData;
import bms.player.beatoraja.song.SongInformation;

/** What is stored in files: settings, replays, courses and scores. */
public final class DataGolden {
    private static final String SKIN = "{\"path\":\"skin/a.json\",\"properties\":{\"option\":[{\"name\":\"o\",\"value\":3}],\"file\":[{\"name\":\"f\",\"path\":\"p\"}],"
            + "\"offset\":[{\"name\":\"x\",\"x\":1,\"y\":2,\"w\":3,\"h\":4,\"r\":5,\"a\":6}],\"number\":[{\"name\":\"n\",\"value\":5}],\"notesOffsetCenter\":2,"
            + "\"noteAdjustment\":[1,2,3,4],\"pendingSelection\":{\"options\":[{\"name\":\"o\",\"value\":1}],\"files\":[{\"name\":\"f\",\"path\":\"q\"}]}}}";

    private DataGolden() {
    }

    public static void write(Golden g) {
        try {
            Path directory = Files.createTempDirectory("golden");
            settings(g, directory);
            replays(g);
            courses(g);
            scores(g);
            songs(g);
        } catch (Exception e) {
            throw new RuntimeException(e);
        }
    }

    /** The form in which the user and password of an IR are stored */
    public static String encrypt(String text) {
        try {
            var key = IRConfig.class.getDeclaredField("KEY");
            key.setAccessible(true);
            return CipherUtils.encrypt(text, (String) key.get(null), "AES");
        } catch (Exception e) {
            throw new RuntimeException(e);
        }
    }

    private static void settings(Golden g, Path directory) throws IOException {
        Path file = directory.resolve("p/config_player.json");
        Files.createDirectories(file.getParent());
        var defaults = new java.util.EnumMap<ControllerBackend, Map<String, String>>(ControllerBackend.class);
        Map<String, String> last = Map.of();
        for (var backend : ControllerBackend.values()) {
            var player = PlayerConfig.readPlayerConfig(directory.toString(), "p", backend);
            g.line("player_default", backend.name(), "=", RandomJson.difference(last, player));
            last = RandomJson.leaves(RandomJson.parse(RandomJson.write(player)));
            defaults.put(backend, last);
        }
        var player = new PlayerConfig();
        player.validate();

        player.setIndependentPlaySides(true);
        var template = RandomJson.parse(RandomJson.write(player));
        put(template, "skinHistory", "[" + SKIN + "," + SKIN.replace("a.json", "b.json") + "]");
        put(template, "rightSideSkinHistory", "[" + SKIN + "]");
        template.get("skin").addChild(RandomJson.parse(SKIN));
        put(template, "secondaryScoringRuleIds", "[\"lr2\",\"bemuse\",\"lr2\",\"none\"]");
        put(template, "primaryScoringRuleIds", "{\"BEAT_7K\":\"lr2\",\"POPN_9K\":\"raindrop\",\"X\":\"lr2\",\"BEAT_5K\":\"none\",\"BEAT_14K\":\"beatoraja\"}");
        put(template, "selectShortcuts", "{\"SCREENSHOT\":300,\"X\":1,\"AUTOPLAY\":-1,\"FOLDER_UPDATE\":131}");
        put(template, "irconfig", "[{\"irname\":\"A\",\"irsend\":1,\"importrival\":true},{\"irname\":\"B\",\"cuserid\":\"NGZcErrFMuD47ohZgTQxBw==\"},{\"irname\":\"A\"}]");
        put(template, "mode", "\"BEAT_14K\"");
        put(template, "id", "\"other\"");
        put(template, "mode7.sdlController", "[{\"name\":\"c\",\"keys\":[1,2,3,4,5,6,7,8,9],\"start\":300,\"select\":5,\"analogScratch\":true}]");
        put(template, "mode7.sdlRawController", "[{\"name\":\"c\",\"keys\":[1,2,3],\"sdlRawButtonMap\":[1,2,900],\"sdlRawAxisMap\":[0,1],\"sdlRawAxisInverted\":[true,false]}]");
        put(template, "mode14.battle2PPlayconfig", "{\"hispeed\":2.5,\"judgetype\":\"Lowest\"}");
        for (int i = 0; i < 420; i++) {
            String json = i == 0 ? template.toJson(OutputType.json) : i < 4 ? new String[] {"null", "{", "[]"}[i - 1]
                    : RandomJson.damage(g.random, template, 6);
            var backend = ControllerBackend.values()[g.random.nextInt(ControllerBackend.values().length)];
            Files.writeString(file, json);
            var read = PlayerConfig.readPlayerConfig(directory.toString(), "p", backend);
            g.line("player", backend.name(), RandomJson.encode(json), "=", RandomJson.difference(defaults.get(backend), read));
        }

        var config = new Config();
        config.validate();
        g.line("config_default", "=", RandomJson.difference(Map.of(), config));
        var base = RandomJson.leaves(RandomJson.parse(RandomJson.write(config)));
        template = RandomJson.parse(RandomJson.write(config));
        put(template, "obsCommands", "[{\"timing\":\"PLAY_START\",\"action\":\"SetScene\",\"targetScene\":\"a\",\"targetSource\":\"b\",\"transitionScene\":\"c\"}]");
        put(template, "startupMonitor", "{\"name\":\"m\",\"x\":10,\"y\":-20}");
        put(template, "webhookUrl", "[\"https://discord.com/api/webhooks/12/abc\",\"http://x\",\"https://canary.discord.com/api/v9/webhooks/34/x-y\"]");
        put(template, "webhookAvatar", "\"https://example.com/a.png\"");
        put(template, "bmsroot", "[\"/bms\",\"songs/x\",\"\"]");
        for (String old : new String[] {"zipSongArchives", "enableBmsBrewer", "bmsBrewer", "enableHttp", "ircache"}) put(template, old, "true");
        Path system = directory.resolve("config_sys.json");
        for (int i = 0; i < 260; i++) {
            String json = i == 0 ? template.toJson(OutputType.json) : RandomJson.damage(g.random, template, 6);
            Files.writeString(system, json);
            var read = Config.read(system, StandardCharsets.UTF_8);
            if (read != null) read.validate();
            g.line("config", RandomJson.encode(json), "=", read == null ? "null" : RandomJson.difference(base, read));
        }
    }

    /** Sets the member at the path, which may be new. */
    private static void put(JsonValue root, String path, String json) {
        String[] names = path.split("\\.");
        for (int i = 0; i < names.length - 1; i++) root = root.get(names[i]);
        root.remove(names[names.length - 1]);
        root.addChild(names[names.length - 1], RandomJson.parse(json));
    }

    private static <T> T read(Class<T> type, String text) {
        var json = new Json();
        json.setIgnoreUnknownFields(true);
        try {
            return json.fromJson(type, text);
        } catch (RuntimeException e) {
            return null;
        }
    }

    private static void replays(Golden g) {
        var r = g.random;
        for (int i = 0; i < 200; i++) {
            var replay = new ReplayData();
            replay.player = "p";
            replay.mode = r.nextInt(3);
            replay.gauge = r.nextInt(6);
            replay.keyboardEventKeys = new int[] {1, 2, 2, 300, -1};
            replay.mouseScratchEventKeys = r.nextBoolean() ? null : new int[r.nextInt(5) == 0 ? 257 : 3];
            replay.controllerEventKeys = new int[] {5};
            replay.primaryScoringRuleId = "lr2";
            replay.chartModifiers = new ReplayData.ChartModifiers();
            replay.chartModifiers.scrollRate = 0.3;
            var config = new PlayerConfig();
            config.setKeyJudgeWindowRateGood(80);
            config.setGaugeAutoShift(r.nextInt(5));
            replay.scoringSettings = ReplayData.ScoringSettings.capture(config);
            replay.pattern = new PatternModifyLog[] {new PatternModifyLog(1.5, new int[] {1, 0}), null, new PatternModifyLog(-1, new int[0])};
            replay.laneShufflePattern = new int[][] {{1, 2, 3}, {4}};
            replay.rand = new int[] {1, 2};
            replay.keyModeConvert = r.nextInt(8) - 2;
            replay.sevenToNinePattern = r.nextInt(8);
            replay.sevenToNineType = r.nextBoolean() ? null : r.nextInt(3);
            replay.doubleMirrorScratch = r.nextInt(3);
            replay.doubleoption = r.nextInt(5);
            replay.config = new PlayConfig();
            replay.config2P = r.nextBoolean() ? null : new PlayConfig();
            var logs = new KeyInputLog[r.nextInt(12)];
            for (int j = 0; j < logs.length; j++) logs[j] = new KeyInputLog(r.nextInt(8) == 0 ? -5 : r.nextLong() >>> (1 + r.nextInt(60)), r.nextInt(130), r.nextBoolean());
            replay.keylog = logs;
            if (r.nextInt(3) > 0) replay.shrink();
            String json = RandomJson.damage(r, RandomJson.parse(RandomJson.write(replay)), 4);
            if (replay.keyinput != null && r.nextInt(6) > 0) {
                var all = RandomJson.parse(json);
                String input = replay.keyinput;
                if (r.nextInt(6) == 0) input = r.nextBoolean() ? input.substring(0, r.nextInt(input.length())) : input.replace("=", "");
                put(all, "keyinput", "\"" + input + "\"");
                json = all.toJson(OutputType.json);
            }
            var read = read(ReplayData.class, json);
            String setting = "null";
            boolean valid = false;
            if (read != null) {
                var s = KeyModeConvert.Setting.fromReplay(read, new KeyModeConvert.Setting(KeyModeConvert.OFF, 3, 0, 0));
                setting = s.convert().name() + "," + s.sevenToNinePattern() + "," + s.sevenToNineType() + "," + s.doubleMirrorScratch() + ","
                        + KeyModeConvert.isBattle(read) + "," + KeyModeConvert.normalizeDoubleOption(read.doubleoption);
                valid = read.validate();
            }
            g.line("replay", RandomJson.encode(json), "=", read == null ? "null" : RandomJson.difference(Map.of(), read), valid, setting);
        }
    }

    private static void courses(Golden g) {
        var r = g.random;
        for (int i = 0; i < 160; i++) {
            var course = new CourseData();
            course.setName("course");
            var songs = new SongData[1 + r.nextInt(3)];
            for (int j = 0; j < songs.length; j++) {
                songs[j] = new SongData();
                songs[j].setTitle("song " + j);
                songs[j].setMd5(r.nextInt(6) == 0 ? "" : "0123");
                songs[j].setSha256(r.nextInt(3) == 0 ? "" : "abc");
                songs[j].setPath("a/b.bms");
                songs[j].setUrl("http://x");
                songs[j].setNotes(100);
                songs[j].setFavorite(5);
                if (r.nextBoolean()) songs[j].getSongReview();
            }
            course.setSong(songs);
            var constraints = new CourseData.CourseDataConstraint[r.nextInt(6)];
            for (int j = 0; j < constraints.length; j++) constraints[j] = CourseData.CourseDataConstraint.values()[r.nextInt(14)];
            course.setConstraint(constraints);
            course.setTrophy(new CourseData.TrophyData[] {new CourseData.TrophyData("silver", 5, 70), new CourseData.TrophyData("gold", 2.5f, 85), new CourseData.TrophyData(null, 1, 1),
                    new CourseData.TrophyData("x", 0, 85)});
            String json = RandomJson.damage(r, RandomJson.parse(RandomJson.write(course)), 4);
            var read = read(CourseData.class, json);
            // An exception in the original
            if (read != null && read.getConstraint() != null && java.util.Arrays.asList(read.getConstraint()).contains(null)) continue;
            boolean valid = read != null && read.validate();
            boolean shrink = valid && r.nextInt(3) == 0;
            if (shrink) read.shrink();
            g.line("course", RandomJson.encode(json), valid, shrink, "=", read == null ? "null" : valid ? RandomJson.difference(Map.of(), read) : "invalid",
                    valid && read.isClassCourse());
        }
    }

    private static ScoreData score(Random r) {
        var score = new ScoreData(Mode.values()[r.nextInt(Mode.values().length)]);
        score.setSha256("abc");
        score.setMode(r.nextInt(20) - 1);
        score.setClear(r.nextInt(13) - (r.nextInt(9) == 0 ? 1 : 0));
        score.setDate(r.nextInt());
        score.setPlaytime(r.nextInt(3) == 0 ? -1 : r.nextInt(100_000));
        score.setPlaycount(r.nextInt(10));
        score.setClearcount(r.nextInt(5));
        for (int judge = 0; judge < 6; judge++) {
            score.addJudgeCount(judge, true, r.nextInt(30) - (r.nextInt(60) == 0 ? 20 : 0));
            score.addJudgeCount(judge, false, r.nextInt(30));
        }
        score.setCombo(r.nextInt(100));
        score.setNotes(r.nextInt(6) == 0 ? 0 : 100 + r.nextInt(3));
        if (r.nextInt(3) == 0) {
            score.setNativeScore(r.nextInt(100_000));
            score.setNativeMaxScore(r.nextInt(100_000));
        }
        score.setPassnotes(r.nextInt(100));
        if (r.nextInt(3) > 0) score.setMinbp(r.nextInt(100));
        if (r.nextInt(3) > 0) score.setAvgjudge(r.nextInt(100_000));
        score.setTrophy("gGh");
        score.setRandom(r.nextInt(5));
        score.setOption(r.nextInt(100));
        score.setSeed(r.nextInt(1000));
        score.setAssist(r.nextInt(3));
        score.setGauge(r.nextInt(6));
        score.setState(r.nextInt(3));
        score.setDeviceType(r.nextInt(3) == 0 ? null : BMSPlayerInputDevice.Type.values()[r.nextInt(3)]);
        if (r.nextInt(3) > 0) {
            int[] ghost = new int[r.nextInt(120)];
            for (int i = 0; i < ghost.length; i++) ghost[i] = r.nextInt(6);
            score.encodeGhost(ghost);
            if (r.nextInt(12) == 0 && score.getGhost() != null && score.getNotes() > 0) score.setGhost(score.getGhost().substring(0, r.nextInt(score.getGhost().length())));
        }
        return score;
    }

    private static void score(Golden g, String name, ScoreData s) {
        var ghost = s.decodeGhost();
        g.line(name, s.getSha256(), s.getMode(), s.getClear(), s.getDate(), s.getPlaytime(), s.getPlaycount(), s.getClearcount(),
                new int[] {s.getEpg(), s.getEgr(), s.getEgd(), s.getEbd(), s.getEpr(), s.getEms()},
                new int[] {s.getLpg(), s.getLgr(), s.getLgd(), s.getLbd(), s.getLpr(), s.getLms()}, s.getCombo(), s.getNotes(), s.getNativeScore(),
                s.getNativeMaxScore(), s.getPassnotes(), s.getMinbp(), s.getAvgjudge(), s.getTrophy(), s.getGhost() == null ? "null" : RandomJson.encode(s.getGhost()), s.getRandom(), s.getOption(),
                s.getSeed(), s.getAssist(), s.getGauge(), s.getState(), s.getDeviceType() == null ? "null" : s.getDeviceType().name(), s.getPlaymode().name(),
                "=", s.toString(), s.validate(), s.getExscore(), s.getRuleScore(), s.getRuleMaxScore(), s.getRuleProgressMaximum(37), ghost == null ? "null" : ghost);
    }

    private static void scores(Golden g) {
        for (int i = 0; i < 150; i++) {
            var score = score(g.random);
            score(g, "score", score);
            for (int j = 0; j < 3; j++) {
                var other = score(g.random);
                score(g, "score", other);
                boolean updateScore = g.random.nextInt(4) > 0;
                boolean updated = score.update(other, updateScore);
                long stage = g.random.nextInt(4) == 0 ? -1 : g.random.nextInt(8) == 0 ? Long.MAX_VALUE : g.random.nextInt(1000);
                score.addPlaytime(stage);
                g.line("score_update", updateScore, stage, "=", updated, ChartDump.hash(score.toString()), score.getNativeScore(), score.getNativeMaxScore(),
                        score.getSeed(), score.getPlaytime());
            }
            g.line("score_end");
        }
        for (var trophy : ScoreData.SongTrophy.values()) g.line("trophy", trophy.ordinal(), "=", trophy.character);
    }

    private static void songs(Golden g) {
        var r = g.random;
        for (int i = 0; i < 120; i++) {
            var info = new SongInformation();
            var distribution = new StringBuilder(r.nextBoolean() ? "#" : "");
            int length = (r.nextInt(4) == 0 ? r.nextInt(60) : r.nextInt(4) * 70);
            for (int j = 0; j < length; j++) distribution.append(r.nextInt(80) == 0 ? "-" : Character.toString("0123456789abczZA".charAt(r.nextInt(16))));
            info.setDistribution(distribution.toString());
            var speeds = new StringBuilder();
            for (int j = r.nextInt(9); j >= 0; j--) speeds.append(r.nextInt(25) == 0 ? "x" : r.nextInt(3) == 0 ? "1.5e2" : "120.0").append(j > 0 ? "," : "");
            info.setSpeedchange(speeds.toString());
            var lanes = new StringBuilder();
            for (int j = r.nextInt(9); j >= 0; j--) lanes.append(r.nextInt(25) == 0 ? "" : r.nextInt(30)).append(j > 0 ? "," : "");
            info.setLanenotes(lanes.toString());
            g.line("information", distribution.toString(), speeds.toString(), lanes.toString(), "=",
                    java.util.Arrays.deepToString(info.getDistributionValues()).replace(" ", ""),
                    java.util.Arrays.deepToString(info.getSpeedchangeValues()).replace(" ", ""),
                    java.util.Arrays.deepToString(info.getLanenotesValues()).replace(" ", ""));
        }
        for (int i = 0; i < 120; i++) {
            var missing = new java.util.ArrayList<ResourceCheck.Missing>();
            var text = new StringBuilder();
            for (int j = r.nextInt(5); j > 0; j--) {
                var m = new ResourceCheck.Missing(ResourceCheck.Type.values()[r.nextInt(5)], r.nextInt(40) - 1,
                        new String[] {"a.wav", "\u66f2 \"x\"\\", "\n\t\r\u0001", ""}[r.nextInt(4)], r.nextInt(3), r.nextBoolean());
                missing.add(m);
                text.append(m.type().ordinal()).append(':').append(m.id()).append(':').append(m.name()).append(':').append(m.events()).append(':')
                        .append(m.caseOnly() ? 1 : 0).append('/');
            }
            var check = new ResourceCheck(r.nextInt(3) * 700, r.nextInt(9), r.nextInt(3) * 50, r.nextInt(3), missing);
            String json = check.toJson();
            int content = r.nextInt(256);
            var parsed = ResourceCheck.parseMissing(json);
            var found = r.nextInt(3);
            ResourceCheck again;
            try {
                again = check.recheck(name -> found == 2 || found == 1 && (name.equals("a.wav") || name.isEmpty()));
            } catch (IOException e) {
                throw new RuntimeException(e);
            }
            g.line("resources", check.getSoundEvents(), check.getSoundMissingEvents(), check.getBgaRefs(), check.getBgaMissing(), RandomJson.encode(text.toString()), content, found, "=",
                    RandomJson.encode(json), parsed.equals(missing), check.getSoundRatePermille(), check.getBgaRatePermille(), check.applyContent(content),
                    again.getSoundMissingEvents(), again.getBgaMissing(), again.getMissing().size());
        }
    }
}
