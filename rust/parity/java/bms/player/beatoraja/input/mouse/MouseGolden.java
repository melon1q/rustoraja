package bms.player.beatoraja.input.mouse;

import java.util.Arrays;

import bms.player.beatoraja.Golden;

public final class MouseGolden {
    private static final int[] EDGES = {0, 1, -1, 7, 640, 1280, -1920, 100000, Integer.MAX_VALUE, Integer.MIN_VALUE};

    public static void write(Golden g) {
        for (int i = 0; i < 400; i++) {
            int value = coordinate(g), skin = coordinate(g), window = coordinate(g);
            g.line("skin_xy", value, skin, window, "=", MouseCoordinates.skinX(value, skin, window),
                    MouseCoordinates.skinY(value, skin, window));
        }
        var position = new MouseScratchPosition();
        boolean centered = false;
        for (int i = 0; i < 400; i++) {
            if (g.random.nextInt(12) == 0) { position.invalidate(); g.line("position_invalidate", "=", state(position)); }
            if (g.random.nextInt(4) == 0) centered = !centered;
            boolean deliver = g.random.nextInt(5) != 0;
            int x = coordinate(g), y = coordinate(g), w = coordinate(g), h = coordinate(g);
            position.sample(centered, deliver, x, y, w, h);
            g.line("position", centered, deliver, x, y, w, h, "=", state(position));
        }
        geometry(g);
        queue(g);
    }

    private static String state(MouseScratchPosition p) {
        return p.dx() + "," + p.dy() + "," + p.delivered() + "," + p.recenter();
    }

    private static int coordinate(Golden g) {
        return g.random.nextInt(3) == 0 ? EDGES[g.random.nextInt(EDGES.length)] : g.random.nextInt(4000) - 1000;
    }

    private static void geometry(Golden g) {
        var geometry = new MouseScratchGeometry();
        for (int i = 0; i < 1500; i++) {
            if (g.random.nextInt(25) == 0) { geometry.invalidate(); g.line("geometry_invalidate"); }
            // Mostly identical samples; each field changes now and then
            int change = g.random.nextInt(40);
            long handle = change == 0 ? 2 : 1, monitor = change == 1 ? 7 : 0;
            int w = change == 2 ? 0 : change == 3 ? 800 : 640, h = change == 4 ? -1 : change == 5 ? 600 : 480;
            int bw = change == 6 ? 0 : change == 7 ? 640 : 1280, bh = change == 8 ? 0 : change == 9 ? 480 : 960;
            int x = change == 10 ? -1900 : 20, y = change == 11 ? 50 : 40;
            float sx = change == 12 ? 1.25f : change == 13 ? Float.NaN : 2f, sy = change == 14 ? 1.5f : change == 15 ? Float.NaN : 2f;
            boolean focused = change != 16, iconified = change == 17;
            for (int repeat = g.random.nextInt(3); repeat >= 0; repeat--)
                g.line("geometry", handle, monitor, w, h, bw, bh, x, y, sx, sy, focused, iconified, "=",
                        geometry.sample(handle, monitor, w, h, bw, bh, x, y, sx, sy, focused, iconified));
        }
    }

    private static void queue(Golden g) {
        var batch = new MouseMotionQueue.Batch();
        for (int capacity : new int[] {1, 3, 8, 8, 8, 5000}) {
            var queue = new MouseMotionQueue(capacity);
            g.line("queue_new", capacity);
            if (capacity == 5000) { // More than a batch can hold
                for (int i = 1; i <= 4500; i++) queue.add(i, -i);
                g.line("queue_fill", 4500);
            }
            for (int i = 0; i < 150; i++) {
                switch (g.random.nextInt(10)) {
                    case 0 -> { queue.clear(); g.line("queue_clear"); }
                    case 1 -> {
                        long sum = queue.drain();
                        g.line("queue_sum", "=", (int) (sum >> 32), (int) sum);
                    }
                    case 2, 3, 4 -> {
                        queue.drain(batch);
                        g.line("queue_drain", "=", Arrays.copyOf(batch.dx, batch.size), Arrays.copyOf(batch.dy, batch.size));
                    }
                    default -> {
                        int x = g.random.nextInt(4) == 0 ? 0 : coordinate(g), y = g.random.nextInt(4) == 0 ? 0 : coordinate(g);
                        queue.add(x, y);
                        g.line("queue_add", x, y);
                    }
                }
                g.line("queue_state", "=", queue.isCurrent(batch), queue.isOverflowed());
            }
        }
    }
}
