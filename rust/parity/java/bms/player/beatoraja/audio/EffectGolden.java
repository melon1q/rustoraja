package bms.player.beatoraja.audio;

import bms.player.beatoraja.Golden;

public final class EffectGolden {
    public static void write(Golden g) {
        parameters(g);
        settings(g);
        float[] noise = new float[997];
        for (int i = 0; i < noise.length; i++) noise[i] = g.random.nextFloat() * 1.6f - 0.8f;
        g.line("noise", noise);
        effects(g, noise);
        slots(g, noise);
    }

    private static void parameters(Golden g) {
        for (EffectType type : EffectType.values()) {
            g.line("names", type.ordinal(), "=", EffectParameters.getName(type, 0), EffectParameters.getName(type, 1));
            for (int value = -1; value <= 101; value++)
                g.line("format", type.ordinal(), value, "=", EffectParameters.format(type, 0, value),
                        EffectParameters.format(type, 1, value));
            for (int i = 0; i <= 20; i++) {
                double p = i / 20.0;
                g.line("parameters", type.ordinal(), p, "=", new double[] {EffectParameters.reverbRoomSize(p),
                        EffectParameters.delayMs(p), EffectParameters.delayFeedback(p), EffectParameters.cutoffHz(type, p),
                        EffectParameters.resonanceQ(p), EffectParameters.modulationRateHz(type, p), EffectParameters.driveDb(p)});
            }
        }
    }

    private static int[] integers(Golden g, int maxLength, int min, int max) {
        int[] result = new int[g.random.nextInt(maxLength + 1)];
        for (int i = 0; i < result.length; i++) result[i] = min + g.random.nextInt(max - min + 1);
        return result;
    }

    private static void settings(Golden g) {
        for (int i = 0; i < 200; i++) {
            boolean[] enabled = new boolean[g.random.nextInt(5)];
            for (int j = 0; j < enabled.length; j++) enabled[j] = g.random.nextBoolean();
            int[] types = integers(g, 5, -2, 9), targets = integers(g, 5, -2, 5), params = integers(g, 8, -30, 130);
            var s = EffectSettings.of(enabled, types, targets, params);
            var result = new StringBuilder();
            for (int slot = 0; slot < EffectSettings.SLOTS; slot++)
                result.append(s.isEnabled(slot) ? 1 : 0).append(',').append(s.getType(slot).ordinal()).append(',')
                        .append(s.getTarget(slot).ordinal()).append(',').append(s.getParam(slot, 0)).append(',')
                        .append(s.getParam(slot, 1)).append(',').append(s.isActive(slot) ? 1 : 0).append(';');
            g.line("settings", enabled, types, targets, params, "=", result, s.isAnyActive());
        }
    }

    /** Each effect reads the noise in a loop. At low rates every sample is recorded, otherwise the end of each block. */
    private static void effects(Golden g, float[] noise) {
        for (EffectType type : EffectType.values()) {
            if (type == EffectType.NONE) continue;
            for (int rate : new int[] {2000, 48000, 44100, 8000}) for (int channels = 1; channels <= 2; channels++) {
                var effect = AudioEffect.create(type);
                effect.prepare(rate, channels);
                g.line("effect_new", type.ordinal(), rate, channels);
                int position = 0, blocks = rate == 2000 ? 10 : 40, frames = rate == 2000 ? 70 : 512;
                double p0 = 0, p1 = 0;
                for (int block = 0; block < blocks; block++) {
                    if (block == blocks / 2 && rate == 8000) {
                        effect.reset();
                        g.line("effect_reset");
                    }
                    if (block % 3 == 0) {
                        // The delay starts short enough to be heard within the blocks
                        p0 = g.random.nextInt(block == 0 ? 20 : 101) / 100.0;
                        p1 = g.random.nextInt(101) / 100.0;
                    }
                    float[] buf = new float[frames * channels];
                    for (int i = 0; i < buf.length; i++) buf[i] = noise[position++ % noise.length];
                    effect.setParams(p0, p1);
                    effect.process(buf, 0, frames);
                    int from = rate == 2000 ? 0 : buf.length - 6;
                    g.line("effect", frames, p0, p1, from, "=", java.util.Arrays.copyOfRange(buf, from, buf.length));
                }
            }
        }
    }

    private static void slots(Golden g, float[] noise) {
        for (int channels = 1; channels <= 2; channels++) {
            var slot = new EffectSlot(channels);
            g.line("slot_new", channels);
            int position = 0, rate = 4000;
            var settings = EffectSettings.NONE;
            for (int step = 0; step < 260; step++) {
                if (g.random.nextInt(5) == 0) {
                    int[] types = {0, 1 + g.random.nextInt(7)}, targets = {0, g.random.nextInt(3)};
                    int[] params = {0, 0, g.random.nextInt(101), g.random.nextInt(101)};
                    boolean[] enabled = {false, g.random.nextInt(4) != 0};
                    // Sometimes only the parameters change
                    if (g.random.nextInt(3) == 0) {
                        types[1] = settings.getType(1).ordinal();
                        targets[1] = settings.getTarget(1).ordinal();
                        enabled[1] = true;
                    }
                    settings = EffectSettings.of(enabled, types, targets, params);
                    g.line("slot_settings", enabled, types, targets, params);
                }
                if (g.random.nextInt(60) == 0) rate = new int[] {2000, 4000, 8000}[g.random.nextInt(3)];
                int frames = 1 + g.random.nextInt(80);
                // The buffer can be longer than the block
                float[] buf = new float[(frames + g.random.nextInt(2)) * channels];
                for (int i = 0; i < buf.length; i++) buf[i] = noise[position++ % noise.length];
                slot.update(settings, 1, rate);
                String state = slot.getType().ordinal() + "," + slot.getTarget().ordinal() + "," + (slot.isRunning() ? 1 : 0);
                slot.process(buf, frames);
                g.line("slot", rate, frames, buf.length, "=", state, slot.isRunning(), slot.getFade(), buf);
            }
        }
    }
}
