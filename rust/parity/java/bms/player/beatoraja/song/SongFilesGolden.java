package bms.player.beatoraja.song;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.lang.reflect.Method;
import java.nio.charset.Charset;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Base64;
import java.util.List;
import java.util.Random;

import org.apache.commons.compress.archivers.zip.Zip64Mode;
import org.apache.commons.compress.archivers.zip.ZipArchiveEntry;
import org.apache.commons.compress.archivers.zip.ZipArchiveOutputStream;

import bms.player.beatoraja.ChartDump;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.TestFiles;
import bms.player.beatoraja.song.archive.RarSongArchiveTest;
import bms.player.beatoraja.song.archive.SongArchives;

/** How the files of songs are found, in directories and in archives. */
public final class SongFilesGolden {
    private static final String[] NAMES = {
        "chart.bms", "Chart.BMS", "set/chart.bms", "set/a.wav", "set/A.WAV", "set/se/b.ogg", "譜面/楽曲.bms", "譜面/が.wav", "譜面/か\u3099.wav", "譜面/ソ.ogg",
        "readme.txt", "set/deep/x.bmson", "__MACOSX/set/._a", "._b", "set/", "set/se/", "./c.wav", "set\\d.wav", "É.png", "é.png", "set/bga.png", "other/e.wav",
    };
    private static final String[] UNSAFE = {"../x.bms", "/x.bms", "a//b.wav", "a/../b.wav", "a/./b.wav", "", "set/a.wav", "."};

    private SongFilesGolden() {
    }

    public static void write(Golden g) {
        try {
            Path root = Files.createTempDirectory("song-files-golden");
            try {
                rars(g, root);
                for (int i = 0; i < 160; i++) zip(g, root);
                paths(g);
                for (int i = 0; i < 40; i++) directory(g, Files.createDirectory(root.resolve("directory" + i)));
                crcs(g);
            } finally {
                TestFiles.deleteTree(root);
            }
        } catch (Exception e) {
            throw new IllegalStateException(e);
        }
    }

    private static void rars(Golden g, Path root) throws Exception {
        for (String fixture : new String[] {"COMPRESSED", "SOLID", "RAR5", "RAR5_SOLID", "RAR5_PASSWORD"}) {
            var field = RarSongArchiveTest.class.getDeclaredField(fixture);
            field.setAccessible(true);
            archive(g, root, "rar", Base64.getDecoder().decode((String) field.get(null)));
        }
        Method stored = RarSongArchiveTest.class.getDeclaredMethod("storedRar", byte[].class, byte[].class);
        stored.setAccessible(true);
        var data = (byte[]) stored.invoke(null, "#TITLE a".getBytes(), new byte[0]);
        archive(g, root, "RAR", data);
        for (int i : new int[] {0, 7, 12, 20, 25, 40, 52, 65, 66}) {
            var broken = data.clone();
            broken[i] ^= 1;
            archive(g, root, "rar", broken);
        }
        Method stored5 = RarSongArchiveTest.class.getDeclaredMethod("storedRar5", String.class, byte[].class, long.class, int.class, boolean.class);
        stored5.setAccessible(true);
        byte[] text = "#TITLE b".getBytes();
        archive(g, root, "rar", (byte[]) stored5.invoke(null, "set/楽曲.bms", text, 0L, 0, false));
        archive(g, root, "rar", (byte[]) stored5.invoke(null, "../a.bms", text, 0L, 0, false));
        archive(g, root, "rar", (byte[]) stored5.invoke(null, "a.bms", text, 11L << 10, 0, false));
        archive(g, root, "rar", (byte[]) stored5.invoke(null, "a.bms", text, 12L << 10, 0, false));
        archive(g, root, "rar", (byte[]) stored5.invoke(null, "a.bms", text, 0L, 0, true));
        archive(g, root, "rar", (byte[]) stored5.invoke(null, "a.bms", text, 0L, 8, false));
        archive(g, root, "rar", (byte[]) stored5.invoke(null, "a.bms", text, 0L, 16, false));
    }

    private static void zip(Golden g, Path root) throws Exception {
        Random r = g.random;
        var bytes = new ByteArrayOutputStream();
        boolean prefixed = r.nextInt(8) == 0;
        if (prefixed) bytes.write("some data in front".getBytes());
        var charset = r.nextInt(3) == 0 ? "MS932" : "UTF-8";
        try (var zip = new ZipArchiveOutputStream(bytes)) {
            zip.setEncoding(charset);
            zip.setUseLanguageEncodingFlag(r.nextBoolean());
            zip.setFallbackToUTF8(r.nextBoolean());
            zip.setCreateUnicodeExtraFields(r.nextInt(3) > 0 ? ZipArchiveOutputStream.UnicodeExtraFieldPolicy.NEVER : ZipArchiveOutputStream.UnicodeExtraFieldPolicy.ALWAYS);
            zip.setUseZip64(r.nextInt(4) == 0 ? Zip64Mode.Always : Zip64Mode.AsNeeded);
            if (r.nextInt(4) == 0) zip.setComment("PK\005\006 a comment");
            var names = new ArrayList<>(List.of(NAMES));
            java.util.Collections.shuffle(names, r);
            names.subList(1 + r.nextInt(names.size() - 1), names.size()).clear();
            if (r.nextInt(8) == 0) names.add(UNSAFE[r.nextInt(UNSAFE.length)]);
            for (String name : names) {
                var entry = new ZipArchiveEntry(name);
                byte[] content = r.nextInt(4) == 0 ? new byte[0] : ("content of " + name + r.nextInt(1000)).repeat(1 + r.nextInt(20)).getBytes(StandardCharsets.UTF_8);
                if (entry.isDirectory()) content = new byte[0];
                if (r.nextInt(3) == 0) {
                    var crc = new java.util.zip.CRC32();
                    crc.update(content);
                    entry.setMethod(ZipArchiveEntry.STORED);
                    entry.setSize(content.length);
                    entry.setCrc(crc.getValue());
                }
                if (r.nextInt(3) == 0) entry.setUnixMode(0100644);
                zip.putArchiveEntry(entry);
                zip.write(content);
                zip.closeArchiveEntry();
            }
        }
        byte[] data = bytes.toByteArray();
        // Flags and compression methods that the writer cannot make
        int kind = r.nextInt(12);
        if (kind < 2) {
            for (int i = data.length - 46; i >= 0; i--) {
                if (data[i] == 'P' && data[i + 1] == 'K' && data[i + 2] == 1 && data[i + 3] == 2) {
                    if (kind == 0) data[i + 8] |= 1;
                    else data[i + 10] = 12;
                    break;
                }
            }
        } else if (kind == 2) {
            data = java.util.Arrays.copyOf(data, data.length - 1 - r.nextInt(30));
        }
        archive(g, root, r.nextBoolean() ? "zip" : "ZIP", data);
    }

    private interface Read {
        Object run() throws Exception;
    }

    private static String result(Read read) {
        try {
            return String.valueOf(read.run());
        } catch (Exception e) {
            return "error";
        }
    }

    private static String text(byte[] bytes) {
        return bytes.length + ":" + ChartDump.hash(new String(bytes, StandardCharsets.ISO_8859_1));
    }

    private static void archive(Golden g, Path root, String extension, byte[] data) throws Exception {
        Path directory = Files.createTempDirectory(root, "archive");
        Path file = directory.resolve("s." + extension);
        Files.write(file, data);
        g.line("archive", extension, Base64.getUrlEncoder().withoutPadding().encodeToString(data), "=", result(() -> {
            var contents = SongArchives.readContents(file);
            return ChartDump.hash(String.join("\n", contents.entries())) + "/" + contents.entries().size() + "/" + contents.rootDirectory();
        }));
        List<String> entries;
        String shared;
        try {
            var contents = SongArchives.readContents(file);
            entries = contents.entries();
            shared = contents.rootDirectory();
        } catch (IOException e) {
            entries = List.of("file1.txt", "set/chart.bms");
            shared = null;
        }
        var all = new StringBuilder();
        for (String entry : entries) {
            Path path = SongArchives.virtualPath(file, entry, entry.startsWith("__") || entry.startsWith("._") ? null : shared);
            var resource = SongResources.fromPath(path);
            all.append(path.toString().substring(directory.toString().length())).append('|').append(resource.displayPath().substring(directory.toString().length())).append('|')
                    .append(resource.name()).append('|').append(result(resource::exists)).append('|').append(result(resource::size)).append('|')
                    .append(result(() -> text(SongArchives.readEntry(path)))).append('|').append(result(() -> {
                        try (var in = resource.openStream()) {
                            return text(in.readAllBytes());
                        }
                    })).append('|').append(SongArchives.isChartEntry(entry)).append('\n');
        }
        g.line("entries", "=", ChartDump.hash(all.toString()));
        for (int i = 0; i < 3; i++) {
            Path start = i == 0 ? SongArchives.virtualRoot(file) : shared != null && i == 1 ? SongArchives.virtualRoot(file, shared)
                    : SongArchives.virtualPath(file, entries.isEmpty() ? "x" : entries.get(g.random.nextInt(entries.size())));
            lookups(g, SongResources.fromPath(start), start.getFileName() == null ? "" : start.toString().substring(directory.toString().length() + 1));
        }
        Path target = Files.createDirectory(directory.resolve("out"));
        String chart = entries.isEmpty() ? "x" : entries.get(g.random.nextInt(entries.size()));
        long limit = g.random.nextInt(4) == 0 ? g.random.nextInt(2000) : 1 << 20;
        g.line("extract", chart, limit, "=", result(() -> {
            Path extracted = SongArchives.extractChartWithAudio(SongArchives.virtualPath(file, chart), target, limit, () -> true);
            return target.relativize(extracted) + "|" + files(target);
        }));
        g.line("expand", "=", result(() -> {
            Path expanded = SongArchives.expandToSongDirectory(file);
            return directory.relativize(expanded) + "|" + files(directory);
        }), Files.exists(file));
    }

    private static String files(Path directory) throws IOException {
        var text = new StringBuilder();
        try (var files = Files.walk(directory)) {
            for (Path file : files.filter(Files::isRegularFile).sorted(java.util.Comparator.comparing(Path::toString)).toList())
                text.append(directory.relativize(file)).append(' ').append(text(Files.readAllBytes(file))).append('\n');
        }
        return ChartDump.hash(text.toString());
    }

    /** Names that are found or not from a place in an archive */
    private static void lookups(Golden g, SongResource start, String name) {
        Random r = g.random;
        var lookup = new DirectoryLookup(start.parent());
        var out = new StringBuilder();
        out.append(start.name()).append('|').append(start.parent().name()).append('|').append(result(start::exists)).append('|').append(result(start.parent()::exists)).append('|').append(result(() -> {
            var children = new StringBuilder();
            for (var child : start.list()) children.append(child.name()).append(result(child::isDirectory)).append(',');
            return children;
        })).append('\n');
        String[] names = new String[6];
        for (int i = 0; i < names.length; i++) {
            names[i] = switch (r.nextInt(8)) {
                case 0 -> UNSAFE[r.nextInt(UNSAFE.length)];
                case 1 -> "../" + NAMES[r.nextInt(NAMES.length)];
                case 2 -> NAMES[r.nextInt(NAMES.length)].toUpperCase();
                case 3 -> NAMES[r.nextInt(NAMES.length)].toLowerCase().replaceFirst("^set/", "");
                case 4 -> NAMES[r.nextInt(NAMES.length)].replace('/', '\\');
                case 5 -> "se/../" + NAMES[r.nextInt(NAMES.length)];
                default -> NAMES[r.nextInt(NAMES.length)];
            };
            String query = names[i];
            out.append(result(() -> start.resolve(query).name() + "|" + start.resolve(query).exists())).append('|').append(result(() -> lookup.exists(query))).append('|')
                    .append(result(() -> lookup.fallback(query))).append('|').append(result(() -> lookup.find(query))).append('\n');
        }
        g.line("lookup", name, String.join("|", names), "=", ChartDump.hash(out.toString()));
    }

    private static void directory(Golden g, Path directory) throws IOException {
        Random r = g.random;
        g.line("directory");
        for (int i = 0; i < 9; i++) {
            String name = NAMES[r.nextInt(NAMES.length)].replace('\\', '/');
            if (name.endsWith("/")) continue;
            Path file = directory.resolve(name).normalize();
            Files.createDirectories(file.getParent());
            Files.write(file, new byte[] {1});
            g.line("file", name);
        }
        var folder = new FolderLookup(directory);
        var plain = new DirectoryLookup(SongResources.local(directory));
        for (int i = 0; i < 30; i++) {
            String name = NAMES[r.nextInt(NAMES.length)];
            name = switch (r.nextInt(6)) {
                case 0 -> name.toUpperCase();
                case 1 -> name.toLowerCase();
                case 2 -> name.replace('/', '\\');
                case 3 -> "se/../" + name;
                case 4 -> r.nextInt(4) == 0 ? List.of("", ".", "..", "set/", "/", "a:b").get(r.nextInt(6)) : name.replaceFirst(".*/", "");
                default -> name;
            };
            String query = name;
            g.line("local", name, "=", result(() -> folder.exists(query)), result(() -> folder.fallback(query)), result(() -> folder.find(query)), folder.existsIgnoringCase(query),
                    result(() -> plain.exists(query)), result(() -> plain.fallback(query)));
        }
    }

    private static void paths(Golden g) {
        String[] paths = {
            "/s/a.zip!/b.bms", "/s/a.ZIP!-set/b.bms", "/s/a.zip!", "/s/a.zip!-set", "/s/a.zip", "/s/a.zip!x", "/s/a.zip!/../b.bms", "/s/a.rar!/x/y.bms", "/s/a.zip!-a/../b", "/s/a.rar.zip!/b", "/a.zip!/b.rar!/c",
            "/s/楽.zip!/曲.bms", "/s/a.zip!/x\\y", "/s/a.zip!-x\\y", "/s/b.zip/a.bms", "/s/a.zip!!/b",
        };
        for (String path : paths) {
            Path p = Path.of(path);
            g.line("path", path, "=", SongArchives.isVirtualPath(p), String.valueOf(SongArchives.archivePath(p)), String.valueOf(SongArchives.entryName(p)), SongResources.fromPath(p).displayPath());
        }
        for (String root : new String[] {"null", "set", "a/b", "..", ""})
            for (String name : new String[] {"set/a.bms", "a.bms", "set", "../a", "set\\b.bms"}) {
                String directory = root.equals("null") ? null : root;
                g.line("virtual", root, name, "=", result(() -> SongArchives.virtualPath(Path.of("/s/a.zip"), name, directory)), result(() -> SongArchives.virtualRoot(Path.of("/s/a.zip"), directory)));
            }
    }

    private static void crcs(Golden g) {
        String[] roots = {"/songs", "/more/songs", "/songs/in/side", "relative"};
        for (String path : new String[] {"/songs", "/songs/a", "/", "/more", "/more/songs/x", "/songs/in", "/app/songs/楽曲", "/app", "/applet/x", "relative/a", "a", "", "/songs/é"})
            for (int count = 0; count <= roots.length; count++)
                g.line("crc", path, count, "=", SongUtils.crc32(path, java.util.Arrays.copyOf(roots, count), "/app"));
        g.line("illegal", "=", SongUtils.illegalsongs.length, ChartDump.hash(String.join("", SongUtils.illegalsongs)));
    }
}
