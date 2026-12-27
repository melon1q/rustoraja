package bms.player.beatoraja.song;

import bms.player.beatoraja.Golden;

public final class SongGolden {
    public static void write(Golden g) {
        var review = new SongReview();
        g.line("review_new", "=", review.getFavorite(), review.getHidden(), review.getLevelreview(), review.getLevelreviewText(),
                review.getSha256(), review.getTag(), review.getComment());
        int[] special = {-1, Integer.MIN_VALUE, Integer.MAX_VALUE, 16, 0};
        for (int i = 0; i < 100; i++) {
            int value = i < special.length ? special[i] : g.random.nextInt(20);
            boolean hidden = g.random.nextInt(3) == 0;
            if (hidden) review.setHidden(value); else review.setFavorite(value);
            g.line(hidden ? "review_hidden" : "review_favorite", value, "=", review.getFavorite(), review.getHidden());
        }
        double[] levels = {0, -0.0, -1, 1, 12.5, 16.250, 10, 100, 1200, 0.1, 0.001, 0.0001, 1e-7, 1234567.125, 1e7, 12345678.9,
                1e15, 1e21, 1.5e22, 1e-20, Double.NaN, Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, Double.MAX_VALUE};
        for (int i = 0; i < levels.length + 200; i++) {
            double level = i < levels.length ? levels[i] : g.random.nextDouble() * Math.pow(10, g.random.nextInt(12) - 5);
            review.setLevelreview(level);
            g.line("review_level", level, "=", review.getLevelreview(), review.getLevelreviewText());
        }
    }
}
