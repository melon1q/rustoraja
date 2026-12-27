package bms.player.beatoraja.audio;

import bms.player.beatoraja.Golden;

public final class AudioGolden {
    /** At 34 kHz the 16 kHz band is between 0.45 times the rate and the Nyquist frequency. */
    private static final int[] RATES = {48000, 44100, 34000, 22050, 96000, 8000};

    public static void write(Golden g) {
        for (int i = -3; i <= 10; i++) {
            g.line("effect_type", i, "=", EffectType.of(i).name(), EffectType.of(i).ordinal());
            g.line("effect_target", i, "=", EffectTarget.of(i).name(), EffectTarget.of(i).ordinal());
        }
        for (AudioBus bus : AudioBus.VALUES) g.line("audio_bus", bus.ordinal(), "=", bus.name());
        for (int b = 0; b < EqualizerSettings.BANDS; b++) g.line("band", b, "=", EqualizerSettings.getBandFrequency(b));
        settings(g);
        limiter(g);
        equalizer(g);
    }

    private static void settings(Golden g) {
        float[] special = {0f, -0f, 12f, -12f, 12.001f, -99f, Float.NaN, Float.POSITIVE_INFINITY,
                Float.NEGATIVE_INFINITY, Float.MIN_VALUE, -1e-6f};
        for (int i = 0; i < 80; i++) {
            float[] gains = new float[g.random.nextInt(10)];
            for (int j = 0; j < gains.length; j++)
                gains[j] = g.random.nextBoolean() ? special[g.random.nextInt(special.length)] : g.random.nextFloat() * 40 - 20;
            if (i % 8 == 0) java.util.Arrays.fill(gains, i % 16 == 0 ? 0f : -0f);
            boolean enabled = g.random.nextInt(4) != 0;
            var s = EqualizerSettings.of(enabled, gains);
            g.line("settings", enabled, gains, "=", s.getGains(), s.isFlat(), s.getEffectiveGain(1));
        }
    }

    /** One stateful run per channel count: channels, then a block per line. */
    private static void limiter(Golden g) {
        for (int channels : new int[] {1, 2, 3}) {
            var limiter = new OutputLimiter(channels);
            g.line("limiter_new", channels);
            for (int block = 0; block < 60; block++) {
                int frames = g.random.nextInt(24), rate = RATES[g.random.nextInt(RATES.length)];
                float amplitude = new float[] {0f, 0.5f, 1.2f, 4f, 1e30f}[g.random.nextInt(5)];
                float[] buf = noise(g, frames * channels, amplitude);
                if (buf.length > 0 && block % 6 == 0) buf[g.random.nextInt(buf.length)] = Float.NaN;
                if (buf.length > 0 && block == 40) buf[g.random.nextInt(buf.length)] = Float.NEGATIVE_INFINITY;
                float[] input = buf.clone();
                limiter.process(buf, frames, rate);
                g.line("limiter", frames, rate, input, "=", buf, limiter.getGain(), limiter.isIdle());
            }
            // Long silence, to get back to a gain of exactly 1
            float[] silence = new float[channels * 9600];
            for (int i = 0; i < 25; i++) {
                limiter.process(silence, 9600, 8000);
                g.line("limiter_silence", 9600, 8000, "=", limiter.getGain(), limiter.isIdle());
            }
        }
    }

    private static void equalizer(Golden g) {
        for (int channels : new int[] {1, 2}) {
            var eq = new Equalizer(channels);
            g.line("eq_new", channels);
            for (int step = 0; step < 18; step++) {
                float[] gains = new float[EqualizerSettings.BANDS];
                for (int b = 0; b < gains.length; b++) if (g.random.nextInt(3) != 0) gains[b] = g.random.nextFloat() * 24 - 12;
                boolean enabled = step % 5 != 4;
                eq.setSettings(EqualizerSettings.of(enabled, gains));
                g.line("eq_set", enabled, gains);
                int rate = RATES[step / 3 % RATES.length];
                for (int block = 0; block < 4; block++) {
                    int frames = new int[] {0, 1, 32, 33, 100, 128}[g.random.nextInt(6)];
                    float[] buf = noise(g, frames * channels, 0.8f), input = buf.clone();
                    boolean changed = eq.process(buf, frames, rate);
                    g.line("eq", frames, rate, input, "=", changed, buf, current(eq));
                }
            }
            // The filters ring out until their state is flushed to zero
            float[] active = {6f, -6f, 6f, -6f, 6f, -6f, 6f};
            eq.setSettings(EqualizerSettings.of(true, active));
            g.line("eq_set", true, active);
            float[] input = noise(g, 256 * channels, 0.8f), excited = input.clone();
            boolean processed = eq.process(excited, 256, 48000);
            g.line("eq", 256, 48000, input, "=", processed, excited, current(eq));
            for (int i = 0; i < 60; i++) {
                float[] buf = new float[256 * channels];
                boolean changed = eq.process(buf, 256, 48000);
                g.line("eq_tail", 256, 48000, "=", changed, buf[0], buf[buf.length - 1]);
            }
            eq.setSettings(null);
            g.line("eq_set", false, new float[0]);
            // Returns to the bypass at the same block
            for (int i = 0; i < 120; i++) {
                boolean changed = eq.process(new float[512 * channels], 512, 48000);
                g.line("eq_silence", 512, 48000, "=", changed, current(eq));
            }
        }
    }

    private static String current(Equalizer eq) {
        var result = new StringBuilder();
        for (int b = 0; b < EqualizerSettings.BANDS; b++)
            result.append(b > 0 ? "," : "").append(String.format("%016x", Double.doubleToRawLongBits(eq.getCurrentGain(b))));
        return result.toString();
    }

    private static float[] noise(Golden g, int length, float amplitude) {
        float[] result = new float[length];
        for (int i = 0; i < length; i++) result[i] = (g.random.nextFloat() * 2 - 1) * amplitude;
        return result;
    }
}
