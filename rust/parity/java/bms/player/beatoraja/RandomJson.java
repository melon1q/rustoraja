package bms.player.beatoraja;

import java.util.ArrayList;
import java.util.Map;
import java.util.Random;
import java.util.TreeMap;

import com.badlogic.gdx.utils.Json;
import com.badlogic.gdx.utils.JsonReader;
import com.badlogic.gdx.utils.JsonValue;
import com.badlogic.gdx.utils.JsonWriter;

/** Damages JSON documents at random and compares what is read from them. */
public final class RandomJson {
    private static final String[] TEXTS = {"", " ", "x", "TITLE", "CLEAR", "BEAT_7K", "POPN_9K", "ALL", "lr2", "pulsus", "MAX", "RATE_AAA",
            "skin/default/play/play7.luaskin", "a\u0000b", "\u66f2 / \"1\"\\", "https://discord.com/api/webhooks/12/abc", "http://example.com/table.html",
            "0", "12", "true", "HD", "WINDOW", "FULLSCREEN", "JINPUT", "SDL", "..", "../a", "C:\\bms"};
    private static final long[] LONGS = {-1, 0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 31, 60, 99, 100, 101, 256, 400, 500, 1000, 1001, 5000, 9999, 100_000,
            Integer.MAX_VALUE, Integer.MIN_VALUE};
    private static final double[] DOUBLES = {-1, -0.5, 0, 0.001, 0.01, 0.25, 0.5, 0.99, 1, 1.5, 2, 9.99, 10, 25.5, 100, 1000, 1e9};

    private RandomJson() {
    }

    public static String write(Object value) {
        var json = new Json();
        json.setUsePrototypes(false);
        json.setOutputType(JsonWriter.OutputType.json);
        return json.toJson(value);
    }

    public static JsonValue parse(String text) {
        return new JsonReader().parse(text == null ? "null" : text);
    }

    /** A document with some of the members, up to {@code changes} of which are damaged. */
    static String damage(Random r, JsonValue template, int changes) {
        var root = parse(template.toJson(JsonWriter.OutputType.json));
        var members = new ArrayList<String>();
        for (JsonValue v = root.child; v != null; v = v.next) members.add(v.name);
        java.util.Collections.shuffle(members, r);
        int kept = 1 + r.nextInt(Math.min(members.size(), 6));
        for (String name : members.subList(kept, members.size())) root.remove(name);
        for (int i = r.nextInt(changes + 1); i > 0; i--) change(r, root);
        return root.toJson(JsonWriter.OutputType.json);
    }

    private static void change(Random r, JsonValue root) {
        JsonValue value = root;
        do {
            if (value.size == 0) return;
            value = value.get(r.nextInt(value.size));
        } while (value.isObject() && value.size > 0 && r.nextInt(12) > 0 || value.isArray() && value.size > 0 && r.nextInt(3) > 0);
        // Null is read as a missing member by the port, while the original refuses it or stores it
        if (r.nextInt(25) == 0 && value.parent != null && value.parent.isArray() && !value.isNumber()) {
            value.setType(JsonValue.ValueType.nullValue);
            value.child = null;
            value.size = 0;
        } else if (value.isDouble() || value.isLong() && r.nextInt(8) == 0) {
            value.set(DOUBLES[r.nextInt(DOUBLES.length)], null);
        } else if (value.isLong()) {
            value.set(r.nextInt(3) == 0 ? value.asLong() + r.nextInt(5) - 2 : LONGS[r.nextInt(LONGS.length)], null);
        } else if (value.isBoolean()) {
            value.set(!value.asBoolean());
        } else if (value.isString() || value.isNull()) {
            if (value.isString() || r.nextInt(3) == 0) value.set(TEXTS[r.nextInt(TEXTS.length)]);
        } else if (value.isArray() && value.size > 0) {
            int index = r.nextInt(value.size);
            switch (r.nextInt(3)) {
                case 0 -> value.remove(index);
                case 1 -> value.addChild(value.get(index).isString() ? new JsonValue(value.getString(index))
                        : parse(value.get(index).toJson(JsonWriter.OutputType.json)));
                default -> value.addChild(new JsonValue(JsonValue.ValueType.nullValue));
            }
        }
    }

    /** The leaves of a document. Null, "" and [] are left out: the port has "" or [] instead of null. */
    public static Map<String, String> leaves(JsonValue value) {
        var leaves = new TreeMap<String, String>();
        collect(leaves, "", value);
        return leaves;
    }

    private static void collect(Map<String, String> leaves, String path, JsonValue value) {
        if (value.isObject()) {
            for (JsonValue v = value.child; v != null; v = v.next) collect(leaves, path + "." + v.name, v);
        } else if (value.isArray()) {
            int i = 0;
            for (JsonValue v = value.child; v != null; v = v.next) collect(leaves, path + "." + i++, v);
            if (i > 0) leaves.put(path + ".#", Integer.toString(i));
        } else if (value.isLong()) {
            leaves.put(path, Long.toString(value.asLong()));
        } else if (value.isNumber()) {
            double number = value.asDouble();
            leaves.put(path, number == Math.rint(number) && Math.abs(number) < 1e15 ? Long.toString((long) number) : ChartDump.bits(number));
        } else if (value.isBoolean()) {
            leaves.put(path, value.asBoolean() ? "true" : "false");
        } else if (value.isString() && !value.asString().isEmpty()) {
            leaves.put(path, value.asString());
        }
    }

    /** What has changed from {@code base}, as "path=value" */
    static String difference(Map<String, String> base, Object value) {
        var leaves = leaves(parse(write(value)));
        var text = new StringBuilder("[");
        for (var leaf : leaves.entrySet())
            if (!leaf.getValue().equals(base.get(leaf.getKey()))) text.append(leaf.getKey()).append('=').append(leaf.getValue()).append(';');
        for (String path : base.keySet()) if (!leaves.containsKey(path)) text.append(path).append("=-;");
        return encode(text.toString());
    }

    /** A document in one word */
    public static String encode(String text) {
        return text.replace("%", "%25").replace(" ", "%20").replace("=", "%3d").replace("\n", "%0a").replace("\r", "%0d").replace("\u0000", "%00")
                .replace("\t", "%09");
    }
}
