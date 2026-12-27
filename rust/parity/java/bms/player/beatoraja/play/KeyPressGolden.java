package bms.player.beatoraja.play;

import bms.player.beatoraja.Golden;
import bms.player.beatoraja.play.KeyDensityRegistry.Density;
import bms.player.beatoraja.play.KeyDensityRegistry.Kind;
import bms.player.beatoraja.play.KeyDensityRegistry.Renda;
import bms.player.beatoraja.play.KeyDensityRegistry.Trend;

public final class KeyPressGolden {
    public static void write(Golden g) {
        for (int run = 0; run < 4; run++) run(g, run);
        renda(g);
    }

    /** Frames of random presses, with the log and every kind of computation updated once per frame. */
    private static void run(Golden g, int run) {
        var random = g.random;
        var log = new KeyPressLog();
        var registry = new KeyDensityRegistry();
        var densities = new Density[6];
        long tau = random.nextInt(4) == 0 ? 0 : 200_000 + random.nextInt(1_500_000), delay = 100_000 + random.nextInt(1_000_000);
        for (int i = 0; i < densities.length; i++)
            densities[i] = registry.density(Kind.values()[i % 3], i % 2, i < 3 ? -1 : i - 3, tau, delay);
        var trends = new Trend[] {registry.trend(densities[0], 7, 16_666), registry.trend(densities[4], 0, 40_000)};
        var rendas = new Renda[] {registry.renda(0, -1, 1, 10, 5), registry.renda(1, 1, 3, 2, 0)};
        g.line("log_new", tau, delay);
        configure(g, log);
        long now = random.nextInt(100_000);
        for (int frame = 0; frame < 200; frame++) {
            if (random.nextInt(150) == 0) configure(g, log);
            if (random.nextInt(150) == 0) { log.reset(); g.line("log_reset"); }
            now += random.nextInt(100) == 0 ? 5_000_000 : random.nextInt(40_000);
            int events = random.nextInt(200) == 0 ? 1_100 : random.nextInt(5);
            for (int i = 0; i < events; i++) {
                int lane = random.nextInt(7) - (random.nextInt(20) == 0 ? 1 : 0), key = random.nextInt(3) - (random.nextInt(9) == 0 ? 1 : 0);
                // Some presses are taken in a frame late
                long time = now - random.nextInt(50_000);
                int judge = random.nextInt(7) - 1;
                long fast = random.nextInt(5) - 2;
                switch (random.nextInt(8)) {
                    case 0, 1 -> { key = Math.max(0, key); log.recordRelease(lane, key, time); g.line("release", lane, key, time); }
                    case 2 -> { judge = Math.max(0, judge); log.recordDeferredJudge(lane, judge, fast); g.line("deferred", lane, judge, fast); }
                    default -> { log.recordPress(lane, key, time, judge, fast); g.line("press", lane, key, time, judge, fast); }
                }
            }
            long timer = random.nextInt(50) == 0 ? 1_000 : 0, dropped = log.getDroppedEvents();
            g.line("drain", timer, now - 1_000_000, "=", dropped, log.drain(timer), log.getTotalPressCount(), log.getChangeCount(), log.getLayoutVersion(),
                    log.countPressesAfter(now - 1_000_000));
            if (frame % 20 == 0) for (int lane = -1; lane <= log.getLaneCount(); lane++) lane(g, log, lane);
            long seq = log.getTotalPressCount() - random.nextInt(4_200);
            g.line("history", seq, "=", log.getHistoryLane(seq), log.getHistoryTime(seq));
            registry.update(log, now);
            double[] values = new double[densities.length * 4 + trends.length * 5];
            int n = 0;
            for (var d : densities) {
                values[n++] = d.get();
                values[n++] = d.getPeak();
                values[n++] = d.getAfterPress(0);
                values[n++] = d.getAfterPress(1);
            }
            for (var t : trends) {
                values[n++] = t.getSample(1);
                values[n++] = t.getSample(t.size());
                values[n++] = t.getAverage();
                values[n++] = t.getMax();
                values[n++] = t.isMaxUpdated() ? 1 : 0;
            }
            g.line("update", now, "=", values);
            for (int i = 0; frame % 20 == 0 && i < rendas.length; i++) {
                long[] bins = new long[rendas[i].size() + 2];
                for (int bin = 0; bin < bins.length; bin++) bins[bin] = rendas[i].getBin(bin);
                g.line("renda", i, "=", rendas[i].getPeak(), bins);
            }
        }
    }

    private static void configure(Golden g, KeyPressLog log) {
        int[] players = new int[4 + g.random.nextInt(3)], offsets = new int[players.length];
        for (int i = 0; i < players.length; i++) {
            players[i] = g.random.nextInt(2);
            offsets[i] = g.random.nextInt(3);
        }
        log.configure(players, offsets);
        g.line("configure", players, offsets, "=", log.getLaneCount(), log.findLane(0, 1), log.findLane(1, 2), log.findLane(2, 0));
    }

    private static void lane(Golden g, KeyPressLog log, int lane) {
        long[] counts = new long[KeyPressLog.COUNT_KINDS + 1], slots = new long[(KeyPressLog.SLOTS + 1) * 5];
        for (int kind = 0; kind < counts.length; kind++) counts[kind] = log.getCount(lane, kind);
        for (int slot = 0, n = 0; slot <= KeyPressLog.SLOTS; slot++) {
            slots[n++] = log.getPressTime(lane, slot);
            slots[n++] = log.getReleaseTime(lane, slot);
            slots[n++] = log.getJudge(lane, slot);
            slots[n++] = log.getFastMicro(lane, slot);
            slots[n++] = log.getSlotInterval(lane, slot);
        }
        g.line("lane", lane, "=", log.getLanePlayer(lane), log.getLaneOffset(lane), log.getPressCount(lane), log.getLatestSlot(lane),
                log.getLastInterval(lane), counts, slots);
    }

    /** Presses with exact intervals, to find the bin of each. */
    private static void renda(Golden g) {
        int[][] shapes = {{1, 10, 5}, {0, 4, 1}, {2, 20, 3}, {5, 1, 10}};
        for (int[] shape : shapes) {
            for (int i = 0; i < 150; i++) {
                long interval = i < 60 ? 1_000_000L * 4 / (i + 1) : g.random.nextInt(i < 100 ? 1_500_000 : 200_000);
                var log = new KeyPressLog();
                log.configure(new int[1], new int[1]);
                var registry = new KeyDensityRegistry();
                var renda = registry.renda(0, 0, shape[0], shape[1], shape[2]);
                log.recordPress(0, 0, 0, -1, 0);
                log.recordPress(0, 0, interval, -1, 0);
                log.drain(0);
                registry.update(log, interval);
                int bin = 0;
                while (renda.getBin(bin) == 0) bin++;
                g.line("bin", shape, interval, "=", renda.size(), bin);
            }
        }
    }
}
