package bms.player.beatoraja;

import java.nio.charset.StandardCharsets;
import java.util.Map;
import java.util.TreeMap;

import bms.model.BMSModel;
import bms.model.DecodeLog;
import bms.model.Layer;
import bms.model.LongNote;
import bms.model.MineNote;
import bms.model.NormalNote;
import bms.model.Note;
import bms.model.TimeLine;

/** Text that contains everything in a chart. tests/golden_parity/chart_dump.rs writes the same text. */
public final class ChartDump {
    private ChartDump() {
    }

    /** FNV-1a. With -Ddump=directory the text is also written to a file named after the hash. */
    public static String hash(String text) {
        long hash = 0xcbf29ce484222325L;
        for (byte b : text.getBytes(StandardCharsets.UTF_8)) hash = (hash ^ (b & 0xff)) * 0x100000001b3L;
        String name = String.format("%016x", hash);
        String directory = System.getProperty("dump");
        if (directory != null) {
            try {
                java.nio.file.Files.writeString(java.nio.file.Path.of(directory, name), text);
            } catch (java.io.IOException e) {
                throw new java.io.UncheckedIOException(e);
            }
        }
        return name;
    }

    public static String bits(double value) {
        return String.format("%016x", Double.doubleToLongBits(value));
    }

    public static String log(DecodeLog[] logs) {
        var text = new StringBuilder();
        for (DecodeLog log : logs) text.append(log.getState()).append(' ').append(log.getMessage()).append('\n');
        return text.toString();
    }

    private static String text(String value) {
        return (value == null ? "" : value) + '\n';
    }

    public static String header(BMSModel m) {
        var text = new StringBuilder();
        text.append(m.getMode()).append(' ').append(m.getPlayer()).append(' ').append(bits(m.getBpm())).append(' ')
                .append(m.getDifficulty()).append(' ').append(m.getJudgerank()).append(' ').append(m.getJudgerankType().ordinal()).append(' ')
                .append(m.getJudgeType().bmsRank()).append(' ').append(m.getJudgeType().bmsDefexRank()).append(' ')
                .append(m.getJudgeType().bmsonJudgeRank()).append(' ').append(bits(m.getTotal())).append(' ')
                .append(m.getTotalType().ordinal()).append(' ').append(m.getVolwav()).append(' ').append(m.getBase()).append(' ')
                .append(m.getLnmode()).append(' ').append(m.getLnobj()).append(' ').append(m.getLntype()).append(' ')
                .append(java.util.Arrays.toString(m.getRandom())).append('\n');
        text.append(text(m.getTitle())).append(text(m.getSubTitle())).append(text(m.getGenre())).append(text(m.getArtist()))
                .append(text(m.getSubArtist())).append(text(m.getBanner())).append(text(m.getStagefile())).append(text(m.getBackbmp()))
                .append(text(m.getPreview())).append(text(m.getPlaylevel())).append(text(m.getMD5())).append(text(m.getSHA256()))
                .append(text(m.getPath())).append(text(m.getFullTitle())).append(text(m.getFullArtist()));
        for (String wav : m.getWavList()) text.append("W ").append(text(wav));
        for (String bga : m.getBgaList()) text.append("B ").append(text(bga));
        for (Map.Entry<String, String> value : new TreeMap<>(m.getValues()).entrySet())
            text.append("V ").append(value.getKey()).append('=').append(text(value.getValue()));
        return text.toString();
    }

    public static String timelines(BMSModel m) {
        var text = new StringBuilder();
        for (TimeLine tl : m.getAllTimeLines()) {
            text.append(bits(tl.getSection())).append(' ').append(tl.getMicroTime()).append(' ').append(tl.getMicroStop()).append(' ')
                    .append(bits(tl.getBPM())).append(' ').append(bits(tl.getScroll())).append(' ').append(bits(tl.getSpeed())).append(' ')
                    .append(tl.hasSpeedObj() ? 1 : 0).append(tl.getSectionLine() ? 1 : 0).append(' ').append(tl.getBGA()).append(' ')
                    .append(tl.getLayer());
            for (Layer layer : tl.getEventlayer()) {
                text.append(" E").append(layer.event.type.ordinal()).append(':').append(layer.event.interval);
                for (Layer.Sequence[] sequence : layer.sequence) {
                    text.append(" S");
                    for (Layer.Sequence s : sequence) text.append(s.time).append(':').append(s.isEnd() ? "end" : s.id).append(',');
                }
            }
            for (int i = 0; i < tl.getLaneCount(); i++) note(text.append(" |"), tl.getNote(i));
            for (int i = 0; i < tl.getLaneCount(); i++) note(text.append(" h"), tl.getHiddenNote(i));
            for (Note n : tl.getBackGroundNotes()) note(text.append(" b"), n);
            text.append('\n');
        }
        return text.toString();
    }

    private static void note(StringBuilder text, Note n) {
        if (n == null) {
            text.append('-');
            return;
        }
        text.append(n.getWav()).append(':').append(bits(n.getSection())).append(':').append(n.getMicroTime()).append(':')
                .append(n.getMicroStarttime()).append(':').append(n.getMicroDuration()).append(':').append(n.getState()).append(':')
                .append(n.getMicroPlayTime());
        if (n instanceof NormalNote) text.append('N');
        else if (n instanceof MineNote mine) text.append('M').append(bits(mine.getDamage()));
        else if (n instanceof LongNote ln) text.append('L').append(ln.getType()).append(ln.isEnd() ? 'e' : 's')
                .append(ln.getPair() == null ? "none" : ln.getPair().getMicroTime() + "/" + ln.getPair().getWav());
        for (Note layered : n.getLayeredNotes()) {
            text.append('{');
            note(text, layered);
            text.append('}');
        }
    }
}
