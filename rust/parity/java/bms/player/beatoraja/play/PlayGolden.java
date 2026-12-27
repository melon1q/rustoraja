package bms.player.beatoraja.play;

import bms.player.beatoraja.Golden;

public final class PlayGolden {
    public static void write(Golden g) {
        for (int i = -2; i <= 5; i++) {
            var v = NoteVisibility.of(i);
            for (float[] lane : new float[][] {{0, 1}, {140, 580}, {-33.3f, 721.7f}, {0.1f, 1e9f}})
                g.line("visibility", i, lane[0], lane[1], "=", v.label(), v.bottom(lane[0], lane[1]), v.top(lane[0], lane[1]));
        }
        long[] limits = {8_000, 15_000, 18_000, 21_000, 24_000, 30_000, 40_000, 60_000, 100_000, 120_000, 200_000, 1_000_000};
        for (Integer rank : new Integer[] {null, Integer.MIN_VALUE, -1, 0, 1, 2, 3, 4}) {
            var rules = PulsusNoteRules.forRank(rank);
            for (long limit : limits) for (long time : new long[] {limit, limit + 1, -limit, -limit - 1}) judge(g, rank, rules, time);
            for (long time : new long[] {0, Long.MAX_VALUE, Long.MIN_VALUE}) judge(g, rank, rules, time);
        }
        smoother(g);
        for (int i = 0; i < 500; i++) {
            long start = g.random.nextInt(1000), end = start + g.random.nextInt(200_000), time = start - 5 + g.random.nextInt((int) (end - start) + 10);
            long offset = g.random.nextInt(4001) - 2000;
            double pixels = g.random.nextGaussian() * 500;
            g.line("position_offset", time, offset, start, end, pixels, "=",
                    NotePositionSmoother.positionOffset(time, offset, start, end, pixels));
        }
    }

    private static void judge(Golden g, Integer rank, PulsusNoteRules rules, long time) {
        g.line("pulsus", rank, time, "=", rules.judge(time, false), rules.judge(time, true));
    }

    private static void smoother(Golden g) {
        var smoother = new NotePositionSmoother();
        long chart = 100_000, frame = 5_000_000, origin = 0;
        int rate = 60;
        boolean capped = false;
        for (int i = 0; i < 6000; i++) {
            switch (g.random.nextInt(250)) {
                case 0 -> rate = new int[] {60, 120, 144, 240, 1000, 0, -1}[g.random.nextInt(7)];
                case 1 -> origin = g.random.nextInt(3);
                case 2 -> capped = !capped;
                case 3 -> { smoother.reset(); g.line("smoother_reset"); }
                case 4 -> chart -= 500_000;
                case 5 -> frame += 80_000;
                default -> { }
            }
            // Jitter around the frame period; some draws repeat the chart or frame time
            long period = 1_000_000 / (rate > 0 ? rate : 60), delta = period + Math.round(g.random.nextGaussian() * period * 0.05);
            if (g.random.nextInt(30) != 0) chart += delta;
            if (g.random.nextInt(30) != 0) frame += delta;
            if (capped) g.line("smoother_capped", chart, origin, rate, frame, "=", smoother.sampleCapped(chart, origin, rate, frame));
            else g.line("smoother", chart, origin, rate, "=", smoother.sample(chart, origin, rate));
        }
    }
}
