package bms.player.beatoraja.play;

import java.util.Random;

import bms.model.BMSModel;
import bms.model.Mode;
import bms.player.beatoraja.BMSPlayerMode;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.PlayerResource;
import bms.player.beatoraja.ReplayData;
import bms.player.beatoraja.SampleChart;
import bms.player.beatoraja.ScoreData;
import bms.player.beatoraja.ScoreDataProperty;
import bms.player.beatoraja.input.KeyboardQueueTestSupport;

/** The numbers that skins show for a score, and the choice of the scoring rule */
public final class ScoresGolden {
    private ScoresGolden() {
    }

    public static void write(Golden g) {
        for (int run = 0; run < 150; run++) property(g);
        try {
            for (int run = 0; run < 150; run++) selection(g);
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static ScoreData score(Golden g, String name, int notes) {
        Random r = g.random;
        if (r.nextInt(6) == 0) {
            g.line(name, "null");
            return null;
        }
        var score = new ScoreData(Mode.values()[r.nextInt(Mode.values().length)]);
        score.setNotes(notes);
        int left = notes;
        int[] counts = new int[6];
        double skill = r.nextDouble();
        for (int i = 0; i < 6 && left > 0; i++) {
            counts[i] = r.nextInt((int) (left * skill) + 1);
            left -= counts[i];
            score.addJudgeCount(i, true, counts[i]);
        }
        score.setCombo(r.nextInt(notes + 1));
        if (r.nextInt(4) == 0) {
            score.setNativeScore(r.nextInt(300_000));
            score.setNativeMaxScore(r.nextInt(4) == 0 ? 0 : 300_000);
        }
        int[] maxima = null;
        if (r.nextInt(4) == 0) {
            maxima = new int[notes + 1];
            for (int i = 1; i < maxima.length; i++) maxima[i] = maxima[i - 1] + r.nextInt(300);
            score.setRuleProgressMaxima(maxima);
        }
        score.setClear(r.nextInt(11));
        if (r.nextBoolean()) score.setMinbp(r.nextInt(50));
        score.setPlaycount(r.nextInt(100));
        score.setClearcount(r.nextInt(100));
        g.line(name, score.getPlaymode().ordinal(), notes, counts, score.getCombo(), score.getNativeScore(), score.getNativeMaxScore(),
                maxima == null ? "null" : maxima, score.getClear(), score.getMinbp(), score.getPlaycount(), score.getClearcount());
        return score;
    }

    private static int[] ghost(Random r, int notes) {
        if (r.nextInt(3) == 0) return null;
        int[] ghost = new int[r.nextInt(4) == 0 ? r.nextInt(notes + 3) : notes];
        for (int i = 0; i < ghost.length; i++) ghost[i] = r.nextInt(6);
        return ghost;
    }

    private static void property(Golden g) {
        Random r = g.random;
        var p = new ScoreDataProperty();
        int notes = r.nextInt(10) == 0 ? 0 : 1 + r.nextInt(200);
        g.line("property");
        var score = score(g, "score", notes);
        var rival = score(g, "rival", notes);
        int passed = 0;
        for (int step = 0; step < 12; step++) {
            switch (r.nextInt(12)) {
                case 0 -> { p.clear(); g.line("clear"); }
                case 1 -> { p.update(score); g.line("result"); }
                case 2 -> { p.update(score, rival); g.line("scores"); }
                case 3 -> { int value = r.nextInt(400); p.updateTargetScore(value); g.line("target", value); }
                case 4 -> { int value = r.nextInt(400); p.updateLiveRivalScore(value); g.line("live", value); }
                case 5 -> {
                    int best = r.nextInt(400), other = r.nextInt(400), maximum = r.nextInt(3) == 0 ? r.nextInt(500) : notes * 2;
                    int[] ghost = ghost(r, notes), rivalGhost = ghost(r, notes);
                    p.setTargetScore(best, ghost, other, rivalGhost, notes, maximum);
                    g.line("targets", best, ghost == null ? "null" : ghost, other, rivalGhost == null ? "null" : rivalGhost, notes, maximum);
                }
                case 6 -> { p.clearChartRecords(); g.line("clear_records"); }
                case 7 -> { p.setChartRecords(score); g.line("records"); }
                default -> {
                    passed = r.nextInt(6) == 0 ? r.nextInt(notes + 1) : Math.min(notes, passed + r.nextInt(40));
                    p.update(score, passed);
                    g.line("update", passed);
                }
            }
            state(g, p);
        }
    }

    private static void state(Golden g, ScoreDataProperty p) {
        boolean[][] ranks = new boolean[3][27];
        for (int i = 0; i < 27; i++) {
            ranks[0][i] = p.qualifyRank(i);
            ranks[1][i] = p.qualifyNowRank(i);
            ranks[2][i] = p.qualifyBestRank(i);
        }
        g.line("state", "=", p.getNowScore(), p.getNowEXScore(), p.getNowBestScore(), p.getNowRivalScore(), p.getNowRate(), p.getNowRateInt(),
                p.getNowRateAfterDot(), p.getRivalRateInt(), p.getRivalRateAfterDot(), p.getRate(), p.getNextRank(), p.getRateInt(), p.getRateAfterDot(),
                p.getBestScore(), p.getBestClear(), p.getBestMinBp(), p.getBestMaxCombo(), p.getPlayCount(), p.getClearCount(), p.getBestScoreRate(),
                p.getBestRateInt(), p.getBestRateAfterDot(), p.getNowBestScoreRate(), p.getRivalScore(), p.getRivalScoreRate(), p.getNowRivalScoreRate(),
                ranks[0], ranks[1], ranks[2]);
    }

    private static void selection(Golden g) throws Exception {
        Random r = g.random;
        var mode = r.nextInt(3) > 0 ? Mode.BEAT_7K : Mode.values()[r.nextInt(Mode.values().length)];
        var chart = r.nextInt(6) == 0 ? SampleChart.odd(r) : SampleChart.playable(r, mode, 1 + r.nextInt(2), 0.02 + r.nextDouble() * 0.1);
        chart.write(g);
        var model = chart.decode();
        for (var rule : SecondaryScoringRule.values()) {
            try {
                var info = PrimaryScoringSelection.scoringInfo(rule, model);
                g.line("info", rule.id(), "=", info.notes(), info.maximumScore());
            } catch (java.io.IOException | RuntimeException e) {
                g.line("info", rule.id(), "=", "error");
            }
            int gauge = r.nextInt(9);
            g.line("preview", rule.id(), gauge, "=", name(PrimaryScoringSelection.preview(rule, model, gauge)));
            for (int i = 0; i < 3; i++) {
                var resource = KeyboardQueueTestSupport.allocate(PlayerResource.class);
                var original = r.nextInt(6) == 0 ? Mode.BEAT_14K : model.getMode();
                boolean course = r.nextInt(6) == 0, parameters = r.nextInt(6) > 0;
                var play = r.nextInt(4) > 0 ? BMSPlayerMode.PLAY : new BMSPlayerMode[] {BMSPlayerMode.PRACTICE, BMSPlayerMode.AUTOPLAY, BMSPlayerMode.REPLAY_1}[r.nextInt(3)];
                set(resource, "orgmode", original);
                set(resource, "mode", play);
                if (course) set(resource, "course", new BMSModel[0]);
                if (parameters) set(resource, "chartRuleParameters", BMSPlayerRule.ChartParameters.fromBms(model));
                g.line("resolve", rule.id(), original.ordinal(), play.mode.name(), course, parameters, gauge,
                        "=", name(PrimaryScoringSelection.resolve(rule, model, resource, gauge)));
                var replay = new ReplayData();
                replay.primaryScoringRuleId = r.nextInt(8) == 0 ? null : r.nextInt(8) == 0 ? "x" : rule.id();
                replay.requestedPrimaryScoringRuleId = r.nextInt(3) == 0 ? null : SecondaryScoringRule.values()[r.nextInt(6)].id();
                replay.primaryScoringFallbackReason = r.nextInt(3) == 0 ? null : "reason";
                replay.scoringRuleVersion = r.nextInt(6) == 0 ? 2 : 1;
                replay.scoringFrameUs = r.nextInt(3) == 0 ? 0 : 1000;
                replay.gauge = gauge;
                g.line("replay", replay.primaryScoringRuleId, replay.requestedPrimaryScoringRuleId, replay.primaryScoringFallbackReason,
                        replay.scoringRuleVersion, replay.scoringFrameUs, original.ordinal(), play.mode.name(), course, parameters, gauge,
                        "=", name(PrimaryScoringSelection.resolveReplay(replay, model, resource)));
            }
        }
    }

    private static String name(PrimaryScoringSelection selection) {
        return selection.requested().id() + '/' + selection.effective().id() + '/' + selection.reason();
    }

    private static void set(PlayerResource resource, String name, Object value) throws Exception {
        KeyboardQueueTestSupport.set(resource, PlayerResource.class, name, value);
    }
}
