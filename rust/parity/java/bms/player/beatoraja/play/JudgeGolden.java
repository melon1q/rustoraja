package bms.player.beatoraja.play;

import bms.player.beatoraja.Golden;
import bms.player.beatoraja.play.JudgeProperty.JudgeWindow;
import bms.player.beatoraja.play.JudgeProperty.NoteType;

public final class JudgeGolden {
    private static final int[][] RATES = {{100, 100, 100}, {50, 80, 100}, {400, 25, 100}, {25, 400, 400}, {0, 0, 0}, {100, 0, 0}};

    public static void write(Golden g) {
        for (var property : JudgeProperty.values()) {
            g.line("property", property.ordinal(), "=", property.longnoteMargin, property.longscratchMargin, property.combo,
                    property.miss.ordinal(), property.judgeVanish, property.windowrule.ordinal(), property.windowrule.fixjudge);
            for (int rank : new int[] {0, 1, 25, 33, 50, 70, 75, 100, 125, 133, 200, 400, -50})
                for (int[] rates : RATES) {
                    for (NoteType type : NoteType.values())
                        g.line("uniform", property.ordinal(), rank, rates, type.ordinal(), "=",
                                property.getJudgeWindow(type, rank, rates));
                    millis(g, property, rank, rates);
                }
            for (int i = 0; i < 60; i++) {
                int[] ranks = new int[5], rates = RATES[g.random.nextInt(RATES.length)];
                for (int j = 0; j < ranks.length; j++) ranks[j] = g.random.nextInt(250);
                for (NoteType type : NoteType.values())
                    g.line("ranks", property.ordinal(), ranks, rates, type.ordinal(), "=", property.getJudgeWindow(type, ranks, rates));
            }
            window(g, property);
        }
        for (var rule : JudgeProperty.JudgeWindowRule.values())
            for (int i = 0; i < 5; i++) g.line("rule", rule.ordinal(), i, "=", rule.judgerank[i]);
    }

    private static void millis(Golden g, JudgeProperty property, int rank, int[] rates) {
        g.line("millis", property.ordinal(), rank, rates, "=", property.getNoteJudge(rank, rates),
                property.getLongNoteEndJudge(rank, rates), property.getScratchJudge(rank, rates),
                property.getLongScratchEndJudge(rank, rates));
    }

    private static void window(Golden g, JudgeProperty property) {
        var window = new JudgeWindow(property, 75, RATES[1]);
        for (NoteType type : NoteType.values()) {
            for (int judge = 0; judge < 7; judge++)
                g.line("time", property.ordinal(), type.ordinal(), judge, "=", window.getTime(type, judge, false),
                        window.getTime(type, judge, true), window.hasWindow(type, judge));
            for (int judge = 0; judge < 5; judge++) for (boolean early : new boolean[] {false, true})
                for (int offset = -1; offset <= 1; offset++) {
                    long time = window.getTime(type, judge, early) + offset;
                    g.line("judge", property.ordinal(), type.ordinal(), time, "=", window.getJudge(type, time));
                }
        }
    }
}
