package bms.player.beatoraja.ir;

import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Base64;
import java.util.Random;
import java.util.stream.IntStream;

import bms.model.Mode;
import bms.player.beatoraja.CourseData;
import bms.player.beatoraja.CourseData.CourseDataConstraint;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.PlayerInformation;
import bms.player.beatoraja.RivalDataAccessor;
import bms.player.beatoraja.SampleChart;
import bms.player.beatoraja.ScoreData;
import bms.player.beatoraja.TableData;
import bms.player.beatoraja.input.BMSPlayerInputDevice;
import bms.player.beatoraja.play.BMSPlayerRule;
import bms.player.beatoraja.play.JudgeAlgorithm;
import bms.player.beatoraja.song.SongData;

/** The data sent to an IR as the worker protocol writes it, and the ranking made from what an IR returns. */
public final class IRDataGolden {
    private static final String[] IDS = {"a", "b", "c", "me", "", "rival"};

    private static String json(Object value) {
        String text = IsolatedIRConnection.createJson().toJson(value);
        return Base64.getUrlEncoder().withoutPadding().encodeToString(text.getBytes(StandardCharsets.UTF_8));
    }

    public static void write(Golden g) {
        Random r = g.random;
        for (int i = 0; i < 400; i++) {
            Mode mode = Mode.values()[r.nextInt(Mode.values().length)];
            var chart = i % 2 == 0 ? SampleChart.odd(r) : SampleChart.playable(r, mode);
            chart.write(g);
            var song = new SongData(chart.decode(), false);
            song.setUrl(r.nextBoolean() ? "http://example.com/song" : null);
            song.setAppendurl(r.nextBoolean() ? "http://example.com/chart" : null);
            int lntype = r.nextInt(4) - 1;
            g.line("song", song.getUrl(), song.getAppendurl(), lntype, "=", json(IRWorkerProtocol.Chart.from(new IRChartData(song))),
                    json(IRWorkerProtocol.Chart.from(new IRChartData(song, lntype))));
            if (i % 8 == 0) {
                var course = new CourseData();
                course.setName("Course " + i);
                course.setSong(new SongData[] {song});
                course.setConstraint(new CourseDataConstraint[] {CourseDataConstraint.values()[r.nextInt(CourseDataConstraint.values().length)]});
                var trophy = new CourseData.TrophyData("gold", r.nextInt(100) / 10f, r.nextInt(1000) / 10f);
                course.setTrophy(new CourseData.TrophyData[] {trophy});
                var table = new TableData();
                table.setName("Table");
                var folder = new TableData.TableFolder();
                folder.setName("Folder");
                folder.setSong(new SongData[] {song});
                table.setFolder(new TableData.TableFolder[] {folder});
                table.setCourse(new CourseData[] {course});
                g.line("course", course.getName(), course.getConstraint()[0], trophy.getMissrate(), trophy.getScorerate(), lntype, "=",
                        json(IRWorkerProtocol.Course.from(new IRCourseData(course, lntype))), json(IRWorkerProtocol.Table.from(new IRTableData(table))));
            }
        }
        for (int i = 0; i < 300; i++) score(g, r);
        for (int i = 0; i < 300; i++) ranking(g, r);
    }

    private static void score(Golden g, Random r) {
        var score = new ScoreData();
        int[] counts = r.ints(12, 0, 50).toArray();
        score.setEpg(counts[0]); score.setEgr(counts[1]); score.setEgd(counts[2]); score.setEbd(counts[3]); score.setEpr(counts[4]); score.setEms(counts[5]);
        score.setLpg(counts[6]); score.setLgr(counts[7]); score.setLgd(counts[8]); score.setLbd(counts[9]); score.setLpr(counts[10]); score.setLms(counts[11]);
        score.setSha256("s" + r.nextInt(100));
        score.setPlayer(IDS[r.nextInt(IDS.length)]);
        int[] numbers = r.ints(11, 0, 100).toArray();
        score.setMode(numbers[0]); score.setClear(numbers[1] % 12); score.setCombo(numbers[2]); score.setNotes(numbers[3]); score.setPassnotes(numbers[4]);
        score.setMinbp(numbers[5]); score.setAvgjudge(numbers[6]); score.setOption(numbers[7]); score.setAssist(numbers[8]); score.setGauge(numbers[9]); score.setPlaytime(numbers[10] - 50);
        long date = r.nextLong() >>> 20, seed = r.nextLong();
        score.setDate(date);
        score.setSeed(seed);
        int device = r.nextInt(BMSPlayerInputDevice.Type.values().length + 1), algorithm = r.nextInt(JudgeAlgorithm.values().length + 1), rule = r.nextInt(BMSPlayerRule.values().length + 1);
        if (device > 0) score.setDeviceType(BMSPlayerInputDevice.Type.values()[device - 1]);
        if (algorithm > 0) score.setJudgeAlgorithm(JudgeAlgorithm.values()[algorithm - 1]);
        if (rule > 0) score.setRule(BMSPlayerRule.values()[rule - 1]);
        score.setSkin(r.nextBoolean() ? "skin" : null);
        g.line("score", counts, score.getSha256(), score.getPlayer(), numbers, date, seed, device, algorithm, rule, score.getSkin(), "=",
                json(IRWorkerProtocol.Score.from(new IRScoreData(score))));
    }

    private static void ranking(Golden g, Random r) {
        try {
            var rivals = new RivalDataAccessor();
            var rivalId = r.nextInt(3) == 0 ? null : IDS[r.nextInt(IDS.length)];
            var information = new PlayerInformation();
            information.setId(rivalId);
            var type = Class.forName(RivalDataAccessor.class.getName() + "$RivalData");
            var array = java.lang.reflect.Array.newInstance(type, 1);
            var constructor = type.getDeclaredConstructors()[0];
            constructor.setAccessible(true);
            java.lang.reflect.Array.set(array, 0, constructor.newInstance(information, null));
            var field = RivalDataAccessor.class.getDeclaredField("rivals");
            field.setAccessible(true);
            field.set(rivals, array);
            rivals.close();
            var ranking = new RankingData();
            var player = new IRPlayerData(IDS[r.nextInt(IDS.length)], "me", "");
            g.line("new_ranking", player.id, rivalId);
            for (int update = 0; update < 3; update++) {
                int[] exscores = r.ints(r.nextInt(8), 0, 6).toArray(), ids = r.ints(exscores.length, 0, IDS.length).toArray(), clears = r.ints(exscores.length, 0, 11).toArray();
                var scores = IntStream.range(0, exscores.length).mapToObj(i -> {
                    var dto = new IRWorkerProtocol.Score();
                    dto.id = IDS[ids[i]];
                    dto.player = i % 3 == 0 ? IDS[ids[i]] : "someone";
                    dto.egr = exscores[i];
                    dto.clear = bms.player.beatoraja.ClearType.getClearTypeByID(clears[i]);
                    return dto.toIRScoreData();
                }).toArray(IRScoreData[]::new);
                int local = r.nextInt(8) - 1;
                var localScore = new ScoreData();
                localScore.setEgr(local);
                ranking.updateScore(player, rivals, scores, local < 0 ? null : localScore);
                var result = new StringBuilder();
                for (int i = 0; i < ranking.getTotalPlayer(); i++)
                    result.append(ranking.getScore(i).id).append(':').append(ranking.getScoreRanking(i)).append(':').append(ranking.getPlayerType(i)).append(',');
                for (int clear = 0; clear < 11; clear++) result.append(ranking.getClearCount(clear)).append(',');
                g.line("ranking", exscores, Arrays.stream(ids).mapToObj(String::valueOf).collect(java.util.stream.Collectors.joining(",", "", ids.length == 0 ? "-" : "")), clears, local, "=",
                        ranking.getRank(), ranking.getPreviousRank(), ranking.getLocalRank(), ranking.getState(), result.toString());
            }
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }
}
