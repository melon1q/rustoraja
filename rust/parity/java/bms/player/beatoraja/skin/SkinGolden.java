package bms.player.beatoraja.skin;

import bms.player.beatoraja.Golden;

public final class SkinGolden {
    public static void write(Golden g) {
        double[] values = {0, -0.0, 0.05, 0.999, 1, 9.99, 10, 99.995, 100, 123.456, 999.999, 1000, 12345.678, 99999999, 1e8,
                123456789.987, 2147483647, 2147483648.0, 1e18, 1e300, -0.5, -1, -12.34, -1e10, Double.NaN,
                Double.POSITIVE_INFINITY, Double.NEGATIVE_INFINITY, Double.MIN_VALUE};
        for (int iketa = -1; iketa <= 9; iketa++) for (int fketa = -1; fketa <= 9; fketa++)
            for (int flags = 0; flags < 8; flags++) {
                boolean sign = (flags & 1) != 0;
                int zeropadding = (flags >> 1) + (flags >= 6 ? 2 : 0) - (g.random.nextInt(20) == 0 ? 3 : 0);
                var f = new FloatFormatter(iketa, fketa, sign, zeropadding);
                g.line("formatter_new", iketa, fketa, sign, zeropadding, "=", f.getIketa(), f.getFketa(), f.getSign(),
                        f.getZeropadding(), f.getketaLength(), f.getDigits());
                // The formatter is reused, so stale digits would show up
                for (int i = 0; i < 6; i++) {
                    double value = i < 4 ? values[g.random.nextInt(values.length)]
                            : g.random.nextDouble() * Math.pow(10, g.random.nextInt(9));
                    g.line("format", value, "=", f.calcuateAndGetDigits(value));
                }
            }
    }
}
