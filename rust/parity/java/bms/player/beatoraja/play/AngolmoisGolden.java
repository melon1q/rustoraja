package bms.player.beatoraja.play;

import static bms.player.beatoraja.play.AngolmoisEngine.*;

import java.util.ArrayList;
import java.util.IdentityHashMap;

import bms.player.beatoraja.Golden;

public final class AngolmoisGolden {
    public static void write(Golden g) {
        for (int seed = 0; seed < 25; seed++) chart(g, seed);
    }

    /** A random chart with random inputs, advanced in random steps. Every call to the listener is recorded. */
    private static void chart(Golden g, int seed) {
        var random = g.random;
        var objects = new ArrayList<ChartObject>();
        double position = seed % 3 == 0 ? 0.25 : 1;
        int count = 20 + random.nextInt(60);
        boolean[] busy = new boolean[8];
        for (int i = 0; i < count; i++) {
            position += random.nextInt(5) / 32.0;
            int lane = random.nextInt(8);
            switch (random.nextInt(12)) {
                case 0 -> objects.add(new ChartObject(position, BPM, 1, 90 + random.nextInt(150)));
                case 1 -> objects.add(new ChartObject(position, STOP, random.nextInt(2), random.nextInt(2) == 0 ? 0.0625 : 40.5));
                case 2 -> objects.add(new ChartObject(position, lane, HIDDEN, 0));
                case 3 -> objects.add(new ChartObject(position, lane, MINE, random.nextInt(12) == 0 ? -1 : random.nextInt(90)));
                case 4, 5 -> {
                    objects.add(new ChartObject(position, lane, HEAD, 0));
                    objects.add(new ChartObject(position + (1 + random.nextInt(12)) / 16.0, lane, END, 0));
                }
                case 6 -> objects.add(new ChartObject(position, random.nextBoolean() ? BGM : BGA, random.nextInt(4), 0));
                default -> objects.add(new ChartObject(position, lane, NOTE, 0));
            }
        }
        java.util.Collections.shuffle(objects, random);
        double[] lengths = new double[1 + random.nextInt(8)];
        for (int i = 0; i < lengths.length; i++) lengths[i] = new double[] {1, 1, .75, .5, 1.25}[random.nextInt(5)];
        int rank = random.nextInt(8) - 1;
        double bpm = 100 + random.nextInt(100) + random.nextInt(4) / 4.0;

        var source = objects.toArray(ChartObject[]::new);
        var index = new IdentityHashMap<bms.model.Note, Integer>();
        double[] positions = new double[source.length], values = new double[source.length];
        int[] lanes = new int[source.length], types = new int[source.length];
        for (int i = 0; i < source.length; i++) {
            // The engine copies the objects but keeps the note
            source[i].note = new bms.model.NormalNote(0);
            index.put(source[i].note, i);
            positions[i] = source[i].position;
            values[i] = source[i].value;
            lanes[i] = source[i].lane;
            types[i] = source[i].type;
        }
        var engine = new AngolmoisEngine(source, bpm, lengths, rank);
        g.line("engine_new", positions, lanes, types, values, bpm, lengths, rank, "=", engine.notes, engine.maxScore,
                engine.progressMaxima, engine.originDelayUs);
        var calls = new StringBuilder();
        engine.listener = new Listener() {
            public void judge(ChartObject o, int grade, double signedMs, long frameUs, boolean vanish) {
                calls.append("j,").append(index.get(o.note)).append(',').append(grade).append(',')
                        .append(String.format("%016x", Double.doubleToRawLongBits(signedMs))).append(',').append(frameUs)
                        .append(',').append(vanish ? 1 : 0).append(';');
            }
            public void release(ChartObject o) { calls.append("r,").append(index.get(o.note)).append(';'); }
            public void sound(ChartObject o) { calls.append("s,").append(index.get(o.note)).append(';'); }
        };
        long now = 0, end = (long) (position * 240_000_000 / bpm) + 3_000_000;
        boolean[] keys = new boolean[10];
        while (now < end) {
            long next = now + 1 + random.nextInt(60_000);
            for (int i = random.nextInt(4); i > 0; i--) {
                int key = random.nextInt(random.nextInt(8) == 0 ? 10 : 9);
                // Mostly alternating presses and releases, in any order of time
                boolean down = random.nextInt(10) == 0 ? keys[key] : !keys[key];
                keys[key] = down;
                long us = now + random.nextInt(90_000) - (random.nextInt(20) == 0 ? 5_000 : 0);
                String error = "ok";
                try { engine.offer(key, down, us); } catch (IllegalArgumentException e) { error = e.getMessage(); }
                g.line("offer", key, down, us, "=", error);
            }
            now = next;
            calls.setLength(0);
            calls.append('[');
            engine.advance(now);
            g.line("advance", now, "=", engine.score, engine.gauge, engine.combo, engine.maxCombo, engine.passed, engine.failed,
                    engine.counts, engine.settled(), engine.nextFrameUs, engine.processedUs, calls.toString());
        }
    }
}
