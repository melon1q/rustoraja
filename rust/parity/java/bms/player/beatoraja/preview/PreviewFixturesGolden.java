package bms.player.beatoraja.preview;

import bms.player.beatoraja.*;
import bms.player.beatoraja.ir.RankingData;
import bms.player.beatoraja.skin.SkinType;

/** The charts, plays and rankings that the skin preview shows. Replayed by src/preview/preview_fixtures.rs. */
public final class PreviewFixturesGolden {
    private static String describe(ScoreData score) {
        StringBuilder text = new StringBuilder();
        for (int judge = 0; judge < 5; judge++) {
            text.append(score.getJudgeCount(judge, true)).append(',').append(score.getJudgeCount(judge, false)).append(' ');
        }
        return text + "notes " + score.getNotes() + " combo " + score.getCombo() + " bp " + score.getMinbp()
                + " avg " + score.getAvgjudge() + " dur " + score.getTotalDuration() + " clear " + score.getClear()
                + " ex " + score.getExscore() + " pt " + score.getPlaytime();
    }

    public static String text() {
        StringBuilder out = new StringBuilder();
        PlayerResource resource = new PlayerResource(null, new Config(), new PlayerConfig());
        for (int i = 0; i < PreviewFixtures.RESULT_SCENARIOS.size(); i++) {
            out.append("result " + i + " best " + describe(PreviewFixtures.result(resource, i)) + "\n");
            out.append("now " + describe(resource.getScoreData()) + " gauge " + resource.getGrooveGauge().getValue()
                    + " log " + resource.getGauge()[2].size + " target " + describe(resource.getTargetScoreData()) + "\n");
        }
        for (int i = 0; i < PreviewFixtures.COURSE_SCENARIOS.size(); i++) {
            out.append("course " + i + " best " + describe(PreviewFixtures.courseResult(resource, i)) + "\n");
            out.append("total " + describe(resource.getCourseScoreData()) + " gauge " + resource.getGrooveGauge().getValue() + "\n");
            long hash = 0;
            for (int count : resource.getCourseTimingDistribution()) hash = hash * 31 + count;
            out.append("timing " + hash + "\n");
        }
        for (SkinType type : new SkinType[] {SkinType.PLAY_5KEYS, SkinType.PLAY_7KEYS, SkinType.PLAY_14KEYS,
                SkinType.PLAY_9KEYS, SkinType.PLAY_7KEYS_BATTLE, SkinType.PLAY_24KEYS}) {
            ScoreData[] scores = PreviewFixtures.play(resource, type);
            out.append("play " + type.getId() + " best " + describe(scores[0]) + " target " + describe(scores[1]) + "\n");
        }
        var song = PreviewFixtures.selectChart("Skin Preview", "[ANOTHER]", 1, 4, 12);
        ScoreData mine = PreviewFixtures.selectScore(song, resource, 21, 0.85, ClearType.Hard);
        out.append("select " + describe(mine) + "\n");
        RankingData ranking = PreviewFixtures.ranking(song.getSha256(), song.getNotes(), mine, 40, song.getSha256().hashCode());
        out.append("ranking " + ranking.getRank() + " ");
        for (int i = 0; i < ranking.getTotalPlayer(); i++) {
            out.append(ranking.getScore(i).getExscore()).append(':').append(ranking.getScore(i).clear.id).append(' ');
        }
        return out.append('\n').toString();
    }
}
