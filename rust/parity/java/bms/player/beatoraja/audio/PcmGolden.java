package bms.player.beatoraja.audio;

import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.Base64;
import java.util.Random;

import bms.player.beatoraja.ChartDump;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.song.SongResource;
import bms.player.beatoraja.song.SongResources;

/** Loading, converting, mixing and stretching sounds. */
public final class PcmGolden {
    /** Only tells the loader which format to convert to. */
    private static final class Format extends AbstractAudioDriver<PCM> {
        Format(int channels, int rate) {
            super(1);
            this.channels = channels;
            setSampleRate(rate);
        }
        @Override protected PCM getKeySound(Path p) { return null; }
        @Override protected PCM getKeySound(PCM pcm) { return pcm; }
        @Override protected void disposeKeySound(PCM pcm) { }
        @Override protected void play(PCM wav, int channel, float volume, float pitch, AudioBus bus) { }
        @Override protected void play(AudioElement<PCM> id, float volume, boolean loop) { }
        @Override protected void setVolume(AudioElement<PCM> id, float volume) { }
        @Override protected boolean isPlaying(PCM id) { return false; }
        @Override protected void stop(PCM id) { }
        @Override protected void stop(PCM id, int channel) { }
        @Override protected void setVolume(PCM id, int channel, float volume) { }
    }

    private static final int[] RATES = {44100, 48000, 22050, 8000, 32000, 11025};

    public static void write(Golden g) {
        com.badlogic.gdx.utils.GdxNativesLoader.load();
        java.util.logging.Logger.getGlobal().setLevel(java.util.logging.Level.OFF);
        try {
            for (int i = 0; i < 400; i++) wave(g, i);
            conversions(g);
            mixers(g);
            stretches(g);
            files(g);
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
    }

    private static String hash(PCM<?> pcm) {
        StringBuilder text = new StringBuilder();
        if (pcm instanceof FloatPCM p) for (float x : p.sample) text.append(String.format("%08x", Float.floatToIntBits(x)));
        else if (pcm instanceof ShortPCM p) for (short x : p.sample) text.append(String.format("%04x", x));
        else if (pcm instanceof BytePCM p) for (byte x : p.sample) text.append(String.format("%02x", x));
        else if (pcm instanceof ShortDirectPCM p)
            for (int i = 0; i < p.sample.limit(); i += 2) text.append(String.format("%04x", p.sample.getShort(i)));
        return ChartDump.hash(text.toString());
    }

    private static Object[] describe(PCM<?> pcm) {
        if (pcm == null) return new Object[] {"null"};
        String kind = pcm instanceof FloatPCM ? "float" : pcm instanceof BytePCM ? "byte" : "short";
        return new Object[] {kind, pcm.channels, pcm.sampleRate, pcm.start, pcm.len, hash(pcm)};
    }

    private static void line(Golden g, Object[] call, Object[] result) {
        Object[] values = new Object[call.length + 1 + result.length];
        System.arraycopy(call, 0, values, 0, call.length);
        values[call.length] = "=";
        System.arraycopy(result, 0, values, call.length + 1, result.length);
        g.line(values);
    }

    private static PCM<?> load(byte[] data, String name, int channels, int rate) {
        SongResource resource = new SongResource() {
            @Override public java.io.InputStream openStream() { return new ByteArrayInputStream(data); }
            @Override public String displayPath() { return name; }
            @Override public SongResource parent() { return null; }
            @Override public SongResource resolve(String path) { return null; }
            @Override public String name() { return name; }
            @Override public String cacheKey() { return name; }
            @Override public boolean exists() { return true; }
            @Override public boolean isDirectory() { return false; }
            @Override public long size() { return data.length; }
            @Override public java.util.List<SongResource> list() { return java.util.List.of(); }
            @Override public java.util.Optional<Path> localPath() { return java.util.Optional.empty(); }
            @Override public Path materialize() { return null; }
        };
        var errors = System.err;
        System.setErr(new java.io.PrintStream(java.io.OutputStream.nullOutputStream()));
        try {
            return PCM.load(resource, new Format(channels, rate));
        } finally {
            System.setErr(errors);
        }
    }

    private static void wave(Golden g, int index) {
        Random random = g.random;
        int bits = new int[] {8, 16, 24, 32, 16, 8, 24, 12, 20, 0}[random.nextInt(random.nextInt(4) == 0 ? 10 : 7)];
        int channels = random.nextInt(12) == 0 ? new int[] {0, 6, 3}[random.nextInt(3)] : 1 + random.nextInt(2);
        int format = bits == 32 && random.nextBoolean() ? 3 : random.nextInt(25) == 0 ? 2 : 1;
        int rate = random.nextInt(60) == 0 ? -1 : RATES[random.nextInt(RATES.length)];
        byte[] data = new byte[random.nextInt(30) * Math.max(1, channels * bits / 8) + (random.nextInt(4) == 0 ? random.nextInt(4) : 0)];
        if (format == 3 && random.nextInt(4) != 0) {
            var buffer = ByteBuffer.wrap(data).order(ByteOrder.LITTLE_ENDIAN);
            while (buffer.remaining() >= 4) buffer.putFloat(random.nextFloat() * 2.4f - 1.2f);
        } else {
            random.nextBytes(data);
        }
        if (random.nextInt(3) == 0)
            for (int i = random.nextInt(data.length + 1); i < data.length; i++) data[i] = 0;
        boolean extensible = random.nextInt(3) == 0;
        var file = ByteBuffer.allocate(data.length + 400).order(ByteOrder.LITTLE_ENDIAN);
        file.put((random.nextInt(50) == 0 ? "RIFX" : "RIFF").getBytes()).putInt(data.length + 36);
        file.put((random.nextInt(50) == 0 ? "WAVY" : "WAVE").getBytes());
        chunk(random, file);
        int extra = random.nextInt(6) == 0 ? random.nextInt(5) : 0;
        file.put("fmt ".getBytes()).putInt((extensible ? 40 : 16) + extra);
        file.putShort((short) (extensible ? 0xfffe : format)).putShort((short) channels).putInt(rate).putInt(0).putShort((short) 0)
                .putShort((short) bits);
        if (extensible) file.putShort((short) 22).putShort((short) bits).putInt(0).putShort((short) format).put(new byte[14]);
        file.put(new byte[extra]);
        if (extra % 2 == 1 && random.nextBoolean()) file.put((byte) 0);
        chunk(random, file);
        int length = random.nextInt(8) == 0 ? data.length + random.nextInt(40) - 10 : data.length;
        if (random.nextInt(40) == 0) length = random.nextBoolean() ? -1 : -5;
        file.put("data".getBytes()).putInt(length).put(data);
        int size = random.nextInt(20) == 0 ? random.nextInt(file.position()) : file.position();
        byte[] bytes = java.util.Arrays.copyOf(file.array(), size);
        int toChannels = random.nextInt(3), toRate = random.nextBoolean() ? 0 : RATES[random.nextInt(RATES.length)];
        line(g, new Object[] {"wave", Base64.getUrlEncoder().withoutPadding().encodeToString(bytes), toChannels, toRate},
                describe(load(bytes, "sound.WAV", toChannels, toRate)));
    }

    /** Another chunk, perhaps without the padding after an odd length */
    private static void chunk(Random random, ByteBuffer file) {
        if (random.nextInt(4) != 0) return;
        int length = random.nextInt(12);
        byte[] content = new byte[length];
        random.nextBytes(content);
        file.put("LIST".getBytes()).putInt(length).put(content);
        if (length % 2 == 1 && random.nextBoolean()) file.put((byte) 0);
    }

    /** A sound both sides can build: kind 0 byte, 1 short, 2 float, 3 a float triangle after some silence. */
    private static PCM<?> sound(Golden g, int slot, int kind, int channels, int rate, int start, int len, int total, int zeros) {
        int seed = g.random.nextInt(1 << 20);
        Random random = new Random(seed);
        PCM<?> pcm;
        if (kind == 0) {
            byte[] data = new byte[total];
            for (int i = 0; i < total - zeros; i++) data[i] = (byte) random.nextInt();
            pcm = new BytePCM(channels, rate, start, len, data);
        } else if (kind == 1) {
            short[] data = new short[total];
            for (int i = 0; i < total - zeros; i++) data[i] = (short) random.nextInt();
            if (seed % 2 == 0) {
                pcm = new ShortPCM(channels, rate, start, len, data);
            } else {
                ByteBuffer direct = ByteBuffer.allocateDirect(total * 2).order(ByteOrder.LITTLE_ENDIAN);
                for (short x : data) direct.putShort(x);
                pcm = new ShortDirectPCM(channels, rate, start, len, direct);
            }
        } else {
            float[] data = new float[total];
            for (int i = 0; i < total - zeros; i++)
                data[i] = kind == 2 ? random.nextFloat() * 2 - 1
                        : i < total / 4 ? 0 : Math.abs(i / channels % (100 + i % channels * 31) - 50) / 100f;
            pcm = new FloatPCM(channels, rate, start, len, data);
        }
        g.line("sound", slot, kind, channels, rate, start, len, total, zeros, seed);
        return pcm;
    }

    private static PCM<?> sound(Golden g, int slot, int maxFrames) {
        int channels = 1 + g.random.nextInt(2), frames = 2 + g.random.nextInt(maxFrames);
        int start = g.random.nextBoolean() ? 0 : g.random.nextInt(frames - 1);
        int len = start == 0 && g.random.nextBoolean() ? frames : 1 + g.random.nextInt(frames - start);
        int zeros = g.random.nextInt(3) == 0 ? g.random.nextInt(frames * channels) : 0;
        return sound(g, slot, g.random.nextInt(3), channels, RATES[g.random.nextInt(RATES.length)],
                start * channels, len * channels, frames * channels, zeros);
    }

    private static void conversions(Golden g) {
        for (int i = 0; i < 120; i++) {
            PCM<?> pcm = sound(g, 0, 80);
            int rate = RATES[g.random.nextInt(RATES.length)];
            line(g, new Object[] {"rate", rate}, describe(pcm.changeSampleRate(rate)));
            float speed = 0.5f + g.random.nextFloat() * 1.5f;
            line(g, new Object[] {"frequency", speed}, describe(pcm.changeFrequency(speed)));
            int channels = 1 + g.random.nextInt(3);
            line(g, new Object[] {"channels", channels}, describe(pcm.changeChannels(channels)));
            long length = pcm.len * 1000000L / pcm.sampleRate / pcm.channels;
            for (int j = 0; j < 4; j++) {
                long start = j == 0 ? 0 : g.random.nextInt((int) length + 50);
                long duration = j == 1 ? 0 : g.random.nextInt((int) length + 50);
                line(g, new Object[] {"slice", start, duration}, describe(pcm.slice(start, duration)));
            }
            try (var input = new GdxSoundDriver.WavFileInputStream(pcm)) {
                StringBuilder text = new StringBuilder();
                for (int b = input.read(); b >= 0; b = input.read()) text.append(String.format("%02x", b));
                g.line("to_wav", "=", ChartDump.hash(text.toString()));
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }
    }

    private static void mixers(Golden g) {
        for (int run = 0; run < 24; run++) {
            int channels = 1 + run % 2, sources = 1 + g.random.nextInt(8);
            var mixer = new AudioMixer(sources, channels);
            g.line("mixer", sources, channels);
            PCM<?>[] sounds = new PCM<?>[5];
            for (int i = 0; i < sounds.length; i++) sounds[i] = sound(g, i, 400);
            for (int step = 0; step < 40; step++) {
                int i = g.random.nextInt(sounds.length), channel = g.random.nextInt(3);
                float volume = g.random.nextFloat(), pitch = g.random.nextBoolean() ? 1 : 0.5f + g.random.nextFloat() * 1.5f;
                switch (g.random.nextInt(12)) {
                    case 0, 1, 2 -> {
                        boolean loop = g.random.nextInt(3) == 0;
                        int bus = g.random.nextInt(3);
                        g.line("put", i, channel, volume, pitch, loop, bus, "=",
                                mixer.put(sounds[i], channel, volume, pitch, loop, AudioBus.VALUES[bus]));
                    }
                    case 3 -> { mixer.stop(sounds[i]); g.line("stop", i); }
                    case 4 -> { mixer.stop(sounds[i], channel); g.line("stop_channel", i, channel); }
                    case 5 -> { mixer.setVolume(sounds[i], channel, volume); g.line("volume", i, channel, volume); }
                    case 6 -> {
                        int id = g.random.nextInt(10);
                        mixer.setVolume(id, volume);
                        g.line("volume_id", id, volume);
                    }
                    case 7 -> {
                        if (run % 4 < 2) continue;
                        float[] gains = new float[EqualizerSettings.BANDS];
                        for (int j = 0; j < gains.length; j++) gains[j] = g.random.nextInt(25) - 12;
                        boolean enabled = g.random.nextInt(4) != 0;
                        mixer.setMasterEqualizer(EqualizerSettings.of(enabled, gains));
                        g.line("equalizer", enabled, gains);
                    }
                    default -> {
                        int frames = 1 + g.random.nextInt(300), rate = run % 4 < 2 ? 0 : 44100;
                        float global = g.random.nextBoolean() ? 1 : 0.5f + g.random.nextFloat();
                        float[] out = new float[frames * channels];
                        mixer.mix(out, frames, global, rate);
                        StringBuilder text = new StringBuilder();
                        for (float x : out) text.append(String.format("%08x", Float.floatToIntBits(x)));
                        g.line("mix", frames, global, rate, "=", ChartDump.hash(text.toString()), mixer.isPlaying(sounds[i]) ? 1 : 0, i);
                    }
                }
            }
        }
    }

    private static void stretches(Golden g) {
        for (int i = 0; i < 40; i++) {
            int channels = 1 + i % 2, frames = 1 + g.random.nextInt(i < 10 ? 60 : 12000);
            PCM<?> pcm = sound(g, 0, i % 4, channels, RATES[g.random.nextInt(RATES.length)], 0, frames * channels,
                    frames * channels, g.random.nextInt(3) == 0 ? g.random.nextInt(frames) : 0);
            for (float rate : new float[] {0.5f, 0.75f, 1f, 1.3f, 2f})
                line(g, new Object[] {"stretch", rate}, describe(TimeStretchProcessor.stretch(pcm, rate)));
        }
    }

    /** Decoded files. Lossy ones are compared with a tolerance. */
    private static void files(Golden g) throws IOException {
        Path root = Path.of("../tests/resources/audio"), mp3 = Path.of("../../test/resources/audio/mp3");
        for (String name : new String[] {"stereo-16.flac", "mono-24.flac"}) {
            byte[] data = Files.readAllBytes(root.resolve(name));
            line(g, new Object[] {"flac", name}, describe(load(data, name, 0, 0)));
            line(g, new Object[] {"flac_cut", name, data.length / 2},
                    new Object[] {load(java.util.Arrays.copyOf(data, data.length / 2), name, 0, 0) != null});
        }
        for (Path file : new Path[] {root.resolve("stereo.ogg"), root.resolve("mono.ogg"), mp3.resolve("tone-44100-1.mp3"),
                mp3.resolve("tone-48000-2.mp3"), mp3.resolve("tone-22050-2.mp3")}) {
            PCM<?> pcm = load(Files.readAllBytes(file), file.toString(), 0, 0);
            StringBuilder samples = new StringBuilder();
            for (int i = 0; i < pcm.len; i++)
                if (i % 13 == 0) samples.append(samples.isEmpty() ? "" : ",").append(((ByteBuffer) pcm.sample).getShort((pcm.start + i) * 2));
            g.line("lossy", file.toString().replaceFirst("^(\\.\\./)+(tests|test)/", ""), pcm.channels, pcm.sampleRate, pcm.len, samples.toString());
        }
    }
}
