package bms.player.beatoraja.input.controller;

import bms.player.beatoraja.Golden;

public final class ControllerGolden {
    /** Random operations on a few buttons. The caller applies every change it gets, as the input processors do. */
    public static void write(Golden g) {
        for (int run = 0; run < 12; run++) {
            int capacity = new int[] {1, 4, 128}[run % 3];
            var queue = new ControllerEventQueue(capacity);
            g.line("queue_new", capacity);
            var states = new boolean[32];
            var times = new long[32];
            java.util.Arrays.fill(times, Long.MIN_VALUE);
            long now = 0;
            for (int step = 0; step < 300; step++) {
                now += g.random.nextInt(4) * 1000;
                int duration = g.random.nextInt(4) * 3, key = new int[] {0, 1, 2, 31}[g.random.nextInt(4)];
                switch (g.random.nextInt(step == 0 ? 1 : 12)) {
                    case 0 -> {
                        if (step > 0 && g.random.nextInt(4) != 0) continue;
                        boolean active = step == 0 || g.random.nextInt(5) != 0;
                        states[key] = !states[key];
                        var snapshot = states.clone();
                        if (g.random.nextBoolean()) snapshot[1] = !snapshot[1];
                        queue.reset(active, snapshot);
                        g.line("reset", active, snapshot, states);
                    }
                    case 1, 2, 3, 4, 5, 6 -> {
                        if (g.random.nextInt(30) == 0) key = 32;
                        boolean down = g.random.nextBoolean();
                        queue.offer(key, down);
                        g.line("offer", key, down, "=", queue.isOverflowed());
                    }
                    case 7 -> {
                        int event = queue.pollReady(key, states[key], now, times[key], duration);
                        g.line("ready", key, now, duration, "=", event);
                        if (event >= 0) { states[key] = event != 0; times[key] = now; }
                    }
                    case 8 -> g.line("deferred", now, duration, "=", queue.deferredCount(states, times, now, duration));
                    default -> {
                        int event = queue.pollNext(states, times, now, duration);
                        g.line("next", now, duration, "=", event);
                        if (event >= 0) { states[event / 2] = event % 2 != 0; times[event / 2] = now; }
                    }
                }
            }
        }
    }
}
