package bms.player.beatoraja.input.keyboard;

import java.util.stream.Collectors;
import java.util.stream.Stream;

import com.badlogic.gdx.Input.Keys;

import bms.model.Mode;
import bms.player.beatoraja.DataGolden;
import bms.player.beatoraja.Golden;
import bms.player.beatoraja.MainState.MainStateType;
import bms.player.beatoraja.PlaySide;
import bms.player.beatoraja.PlayerConfig;
import bms.player.beatoraja.RandomJson;
import bms.player.beatoraja.external.discord.DiscordWebhook;
import bms.player.beatoraja.external.obs.ObsControlCommand;
import bms.player.beatoraja.play.JudgeAlgorithm;
import bms.player.beatoraja.select.BarSorter;
import bms.player.beatoraja.select.DifficultyFilter;
import bms.player.beatoraja.select.ModeFilter;
import bms.player.beatoraja.skin.SkinType;
import bms.player.beatoraja.song.SongData;
import bms.player.beatoraja.song.SongInformation;
import bms.player.beatoraja.tool.ToolRegistry;

/** Tables of constants, and small functions on them */
public final class TablesGolden {
    private TablesGolden() {
    }

    private static String name(Enum<?> value) {
        return value == null ? "null" : value.name();
    }

    private static String name(SkinType value) {
        return value == null ? "null" : value.getName().replace(' ', '_');
    }

    private static String text(String text) {
        return text == null ? "null" : "[" + RandomJson.encode(text);
    }

    private static String names(Stream<? extends Enum<?>> values) {
        return values.map(Enum::name).collect(Collectors.joining(",", "[", ""));
    }

    public static void write(Golden g) {
        skins(g);
        keys(g);
        filters(g);
        links(g);
    }

    private static void skins(Golden g) {
        for (int id = -1; id <= SkinType.getMaxSkinTypeID() + 1; id++) g.line("skin_by_id", id, "=", name(SkinType.getSkinTypeById(id)));
        for (var type : SkinType.values())
            g.line("skin", name(type), "=", type.getId(), type.isPlay(), name(type.getMode()), name(type.getLaneMode()), type.isBattle(), name(type.getBattleFallback()),
                    PlaySide.supports(type));
        for (var mode : Mode.values())
            g.line("mode", mode.name(), "=", name(SkinType.getPlaySkinType(mode, false)), name(SkinType.getPlaySkinType(mode, true)), PlaySide.supports(mode),
                    ModeFilter.fromMode(mode).name());
        for (var side : PlaySide.values()) g.line("side", side.name(), "=", text(side.label()), side.other().name());
        for (var algorithm : JudgeAlgorithm.values()) g.line("algorithm", algorithm.name(), "=", JudgeAlgorithm.getIndex(algorithm.name()));
        g.line("sorters", "=", names(Stream.of(BarSorter.values())), names(Stream.of(BarSorter.defaultSorter)));
    }

    private static void keys(Golden g) {
        for (int key = 0; key < 256; key++)
            g.line("key", key, "=", text(Keys.toString(key)), text(WindowsKeyboardMapping.keyName(false, key)), text(WindowsKeyboardMapping.keyName(true, key)),
                    WindowsKeyboardMapping.aliasBit(false, key), WindowsKeyboardMapping.aliasBit(true, key), WindowsKeyboardMapping.isConversionKey(key),
                    KeyboardShortcut.isDigit(key), KeyboardShortcut.isModifier(key));
        for (int bit = 0; bit < 4; bit++) g.line("alias", bit, "=", WindowsKeyboardMapping.aliasScancode(1 << bit));
        for (int code = -5; code < 5; code++) g.line("conversion", code, "=", WindowsKeyboardMapping.conversionKey(code));
        for (int key : new int[] {0, Keys.BACKSLASH, Keys.WORLD_1, Keys.WORLD_2, Keys.A, 244, 245, Keys.SLASH, Keys.EQUALS})
            for (int scan = 0; scan < 0x90; scan++)
                g.line("resolve", key, scan, "=", WindowsKeyboardMapping.resolve(true, key, scan), WindowsKeyboardMapping.resolve(false, key, scan));
        for (var shortcut : KeyboardShortcut.values()) {
            var assignable = new StringBuilder();
            for (int binding = -1; binding < 256 * 8; binding++) assignable.append(shortcut.isAssignable(binding) ? '1' : '0');
            g.line("shortcut", shortcut.name(), "=", shortcut.defaultBinding(), text(shortcut.label()), names(Stream.of(MainStateType.values()).filter(shortcut::activeIn)),
                    names(Stream.of(KeyboardShortcut.values()).filter(shortcut::overlaps)), text(shortcut.scopeLabel()), assignable);
        }
        for (int key = 0; key < 256; key++) {
            var recovery = new StringBuilder();
            int[] legacy = new int[8];
            for (int modifiers = 0; modifiers < 8; modifiers++) {
                recovery.append(KeyboardShortcut.isRecoveryChord(key, modifiers) ? '1' : '0');
                legacy[modifiers] = KeyboardShortcut.legacyChord(key, modifiers);
            }
            g.line("chord", key, "=", recovery, legacy);
        }
    }

    private static void filters(Golden g) {
        for (var filter : ModeFilter.values()) {
            var matches = new StringBuilder();
            for (int mode = -2; mode < 60; mode++) matches.append(filter.matches(mode) ? '1' : '0');
            g.line("mode_filter", filter.name(), "=", text(filter.getDisplayName()), filter.getSkinNumber(), name(filter.getPrimaryMode()), matches);
        }
        g.line("mode_filters", "=", names(Stream.of(ModeFilter.defaultFilters())));
        for (int i = 0; i < 120; i++) {
            var enabled = Stream.of(ModeFilter.values()).filter(filter -> g.random.nextInt(3) == 0).toArray(ModeFilter[]::new);
            var config = new PlayerConfig();
            config.setEnabledModeFilters(enabled);
            var current = ModeFilter.values()[g.random.nextInt(ModeFilter.values().length)];
            int direction = g.random.nextInt(5) - 2;
            g.line("next_mode", names(Stream.of(config.getEnabledModeFilters())), current.name(), direction, "=", ModeFilter.nextEnabled(current, config, direction).name());
        }
        for (int i = 0; i < 300; i++) {
            var song = new SongData();
            song.setNotes(i < 40 ? 100 * i : g.random.nextInt(3000));
            song.setMinbpm(100);
            song.setMaxbpm(g.random.nextInt(3) == 0 ? 120 : 100);
            song.setFeature(g.random.nextInt(1 << 12));
            int[] counts = new int[4];
            for (int j = 0; j < 4; j++) counts[j] = g.random.nextInt(j == 0 ? 200 : 20);
            if (g.random.nextInt(4) > 0) {
                var information = new SongInformation();
                information.setN(counts[0]);
                information.setLn(counts[1]);
                information.setS(counts[2]);
                information.setLs(counts[3]);
                song.setInformation(information);
            }
            g.line("difficulty", song.getNotes(), song.getMaxbpm(), song.getFeature(), song.getInformation() != null, counts, "=",
                    names(Stream.of(DifficultyFilter.values()).filter(filter -> filter.matches(song))),
                    DifficultyFilter.NORMAL.getSimilarityDistance(song));
        }
        for (var filter : DifficultyFilter.values())
            g.line("difficulty_filter", filter.name(), "=", text(filter.getDisplayName()), filter.getSkinNumber(), filter.requiresSongInformation());
    }

    private static void links(Golden g) {
        String[] urls = {"https://discord.com/api/webhooks/123/abc", "https://discordapp.com/api/webhooks/123/abc", "https://canary.discord.com/api/v10/webhooks/1/a_B-c",
                "https://ptb.discord.com/api/webhooks/1/a", "http://discord.com/api/webhooks/1/a", "https://discord.com:443/api/webhooks/1/a", "https://discord.com:444/api/webhooks/1/a",
                "https://user@discord.com/api/webhooks/1/a", " https://discord.com/api/webhooks/1/a ", "https://DISCORD.com/api/webhooks/1/a", "HTTPS://discord.com/api/webhooks/1/a",
                "https://discord.com/api/webhooks/1/a/", "https://discord.com/api/webhooks/1/a?wait=true", "https://discord.com/api/webhooks/1/a?thread_id=5", "https://discord.com/api/webhooks/1/a#x",
                "https://discord.com/api/webhooks/x/a", "https://discord.com/api/webhooks/1", "https://discord.com/api/webhooks/1/a%20b", "https://evil.com/api/webhooks/1/a",
                "https://discord.com.evil.com/api/webhooks/1/a", "https://discord.com/api/webhooks/1/a b", "", " ", "x", "https:", "https://", "https:///a", "https://[::1]/a", "https://a_b/c",
                "https://example.com/a.png", "https://example.com/a.png?x=1&y=%20", "https://example.com/\u753b.png", "https://example.com:99999/a", "https://example.com:/a", "https://ex%61mple.com/a",
                "https://1.2.3.4/a", "https://1.2.3/a", "https://example.com/a#b", "https://user:pw@example.com/a", "//example.com/a", "https://-a.com/", "https://a-.com/", "https://a.com./x",
                "https://example.com/" + "a".repeat(3000), "https://example.com/%zz", "https://example.com/a|b", "https://example.com/\u3000", "https://discord.com/api/v/webhooks/1/a",
                "https://discord.com/api/v10/webhooks/12345678901234567890123/a", "https://example.com/a\\b", "https://example.com/{a}", "https://example.com/'()*,;:@&=+$!~.-_"};
        for (String url : urls) {
            String normalized;
            try {
                normalized = DiscordWebhook.normalizeUrl(url);
            } catch (IllegalArgumentException e) {
                normalized = null;
            }
            String avatar;
            try {
                avatar = DiscordWebhook.normalizeAvatar(url);
            } catch (IllegalArgumentException e) {
                avatar = null;
            }
            g.line("url", text(url), "=", text(normalized), text(avatar));
        }
        for (String action : new String[] {"SetScene", "ShowSource", "HideSource", "StartRecord", "StopRecord", "x", ""})
            for (String timing : new String[] {"PLAY_START", "PLAY", "RESULT_END", "MUSICSELECT_START", "x", "", "PLAY_"})
                for (String scene : new String[] {"", " ", "a", "a".repeat(1024), "a".repeat(1025)})
                    for (String source : new String[] {"", "b"}) {
                        var command = new ObsControlCommand(timing, action, scene, source);
                        g.line("obs", text(timing), text(action), scene.length(), scene.isBlank(), text(source), "=", command.isValid(), text(command.getTargetDisplay()).length());
                    }
        for (String id : new String[] {"", "a", "A", "a-b", "a.b", "a_b", "-a", "a-", "1", "..", "a..b", "a b", "a".repeat(64), "a".repeat(65), "\u3042", "a/b", "con", "nul"})
            g.line("tool", text(id), "=", ToolRegistry.validId(id));
        for (int i = 0; i < 40; i++) {
            var user = g.random.ints(g.random.nextInt(40), 32, i % 4 == 0 ? 0x3000 : 127).collect(StringBuilder::new, StringBuilder::appendCodePoint, StringBuilder::append).toString();
            g.line("ir", RandomJson.encode(DataGolden.encrypt(user)), "=", text(user));
        }
    }
}
