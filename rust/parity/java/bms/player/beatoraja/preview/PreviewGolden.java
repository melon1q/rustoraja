package bms.player.beatoraja.preview;

import bms.player.beatoraja.Golden;

public final class PreviewGolden {
    /** Arguments: source clock, operation. The second clock starts below zero, like System.nanoTime() may. */
    public static void write(Golden g) {
        for (long start : new long[] {0, -3_000, Long.MAX_VALUE - 500_000}) {
            long[] time = {start};
            var clock = new PreviewClock(() -> time[0]);
            g.line("clock_new");
            for (int i = 0; i < 200; i++) {
                time[0] += g.random.nextInt(1000);
                switch (g.random.nextInt(6)) {
                    case 0, 1 -> { clock.setPaused(true); g.line("clock_pause", time[0], 1, "=", clock.now(), clock.isPaused()); }
                    case 2, 3 -> { clock.setPaused(false); g.line("clock_pause", time[0], 0, "=", clock.now(), clock.isPaused()); }
                    case 4 -> {
                        long nanos = g.random.nextInt(5000) - 1000;
                        clock.skip(nanos);
                        g.line("clock_skip", time[0], nanos, "=", clock.now(), clock.isPaused());
                    }
                    default -> g.line("clock_skip", time[0], 0, "=", clock.now(), clock.isPaused());
                }
            }
        }
    }
}
