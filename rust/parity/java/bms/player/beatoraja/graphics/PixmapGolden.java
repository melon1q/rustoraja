package bms.player.beatoraja.graphics;

import java.util.zip.CRC32;

import bms.player.beatoraja.Golden;
import com.badlogic.gdx.graphics.Color;
import com.badlogic.gdx.graphics.Pixmap;
import com.badlogic.gdx.utils.GdxNativesLoader;

/** The drawing operations of the native Pixmap that generated textures use. */
public final class PixmapGolden {
    private static String hash(Pixmap pixmap) {
        var crc = new CRC32();
        var bytes = new byte[pixmap.getPixels().capacity()];
        pixmap.getPixels().duplicate().get(bytes);
        crc.update(bytes);
        return Long.toHexString(crc.getValue());
    }

    public static void write(Golden g) {
        GdxNativesLoader.load();
        for (int i = 0; i < 60; i++) {
            int width = 1 + g.random.nextInt(24), height = 1 + g.random.nextInt(24);
            var pixmap = new Pixmap(width, height, Pixmap.Format.RGBA8888);
            g.line("new", width, height);
            for (int j = 0; j < 12; j++) {
                float alpha = g.random.nextInt(3) == 0 ? 1 : g.random.nextInt(6) == 0 ? 0 : g.random.nextFloat();
                var color = new Color(g.random.nextFloat(), g.random.nextFloat(), g.random.nextFloat(), alpha);
                var channels = new float[] {color.r, color.g, color.b, color.a};
                int x = g.random.nextInt(30) - 4, y = g.random.nextInt(30) - 4;
                int w = g.random.nextInt(20), h = g.random.nextInt(20);
                pixmap.setColor(color);
                switch (g.random.nextInt(9)) {
                    case 0 -> {
                        pixmap.fill();
                        g.line("fill", channels, "=", hash(pixmap));
                    }
                    case 1, 2, 3, 4 -> {
                        pixmap.fillRectangle(x, y, w, h);
                        g.line("fill_rectangle", x, y, w, h, channels, "=", hash(pixmap));
                    }
                    case 5, 6 -> {
                        // Graphs only draw vertical and horizontal lines
                        boolean vertical = g.random.nextBoolean();
                        int x2 = vertical ? x : x + w, y2 = vertical ? y + h : y;
                        pixmap.drawLine(x, y, x2, y2);
                        g.line("draw_line", x, y, x2, y2, channels, "=", hash(pixmap));
                    }
                    case 7 -> {
                        pixmap.drawRectangle(x, y, w + 1, h + 1);
                        g.line("draw_rectangle", x, y, w + 1, h + 1, channels, "=", hash(pixmap));
                    }
                    default -> {
                        int half = 1 + w / 2;
                        pixmap.fillTriangle(x, h, x - half, 0, x + half, 0);
                        g.line("fill_pointer", x, h, half, channels, "=", hash(pixmap));
                    }
                }
            }
            pixmap.dispose();
        }
    }
}
