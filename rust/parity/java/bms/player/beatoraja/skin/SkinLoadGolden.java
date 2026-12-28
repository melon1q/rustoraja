package bms.player.beatoraja.skin;

import java.lang.reflect.Array;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

import com.badlogic.gdx.graphics.Color;
import com.badlogic.gdx.graphics.Texture;
import com.badlogic.gdx.graphics.g2d.SpriteBatch;
import com.badlogic.gdx.graphics.g2d.TextureRegion;
import com.badlogic.gdx.graphics.glutils.ShaderProgram;
import com.badlogic.gdx.math.Matrix4;
import com.badlogic.gdx.math.Rectangle;

import bms.player.beatoraja.*;
import bms.player.beatoraja.play.PlaySkin;
import bms.player.beatoraja.skin.json.JSONSkinLoader;
import bms.player.beatoraja.skin.lua.LuaSkinLoader;
import bms.player.beatoraja.skin.property.*;

/**
 * Loads every skin that comes with the game and records the placement of each object, and what it draws
 * at some times. Conditions and the values of numbers are replaced, since there is no screen.
 */
public final class SkinLoadGolden {
    private static final String[] SKINS = {"../../rust/tests/data/skin/features.json", "graderesult.json", "play10.json", "play5.json", "play24.json", "result.json",
            "play9.json", "play14.json", "select.json", "decide.json", "play7.json", "play24double.json", "skinselect.json",
            "play24.luaskin", "keyconfig/keyconfig.luaskin", "decide/decide.luaskin", "skinselect/skinselect.luaskin",
            "play/play7.luaskin", "result/result.luaskin"};
    private static final long[] TIMES = {0, 333, 1000, 7777};

    private static Path root() {
        Path path = Path.of("").toAbsolutePath();
        while (!path.resolve("skin/default").toFile().isDirectory()) path = path.getParent();
        return path;
    }

    static final class Screen extends MainState {
        Screen() { super(null, null, new TimerManager(() -> 0), null); }
        @Override public void create() {}
        @Override public void render() {}
    }

    /** Collects the draw calls instead of drawing. */
    static class Batch extends SpriteBatch {
        List<Object[]> calls;
        Color current;
        Skin.SkinObjectRenderer renderer;

        private void add(TextureRegion image, Texture texture, float x, float y, float w, float h, float ox, float oy, float angle) {
            int[] region = image == null ? new int[] {0, 0, texture.getWidth(), texture.getHeight()}
                    : new int[] {image.getRegionX(), image.getRegionY(), image.getRegionWidth(), image.getRegionHeight()};
            // Each copy of a 1x1 region moves the edges to the center, so the size may be lost
            if (region[2] <= 1 && region[3] <= 1)
                region = new int[] {(int) ((image.getU() + image.getU2()) / 2 * texture.getWidth()),
                        (int) ((image.getV() + image.getV2()) / 2 * texture.getHeight()), 1, 1};
            calls.add(new Object[] {region, texture.getWidth(), texture.getHeight(), new float[] {x, y, w, h}, new float[] {ox, oy, angle},
                    new float[] {current.r, current.g, current.b, current.a}, renderer.getBlend(), renderer.getType()});
        }
        @Override public void draw(TextureRegion image, float x, float y, float w, float h) {
            add(image, image.getTexture(), x, y, w, h, 0, 0, 0);
        }
        @Override public void draw(TextureRegion image, float x, float y, float ox, float oy, float w, float h, float sx, float sy, float angle) {
            add(image, image.getTexture(), x, y, w, h, ox, oy, angle);
        }
        @Override public void draw(Texture image, float x, float y, float w, float h) {
            add(null, image, x, y, w, h, 0, 0, 0);
        }
        @Override public void setColor(Color color) { current.set(color); }
        @Override public Color getColor() { return current; }
        @Override public void setShader(ShaderProgram shader) {}
        @Override public void setBlendFunction(int source, int destination) {}
        @Override public void flush() {}
        @Override public Matrix4 getTransformMatrix() { return new Matrix4(); }
    }

    private static sun.misc.Unsafe unsafe;

    private static Field field(Object target, String name) throws NoSuchFieldException {
        for (Class<?> type = target.getClass(); type != null; type = type.getSuperclass()) {
            try {
                Field field = type.getDeclaredField(name);
                field.setAccessible(true);
                return field;
            } catch (NoSuchFieldException e) { /* in a super class */ }
        }
        throw new NoSuchFieldException(name);
    }

    private static Object get(Object target, String name) throws ReflectiveOperationException {
        return field(target, name).get(target);
    }

    /** Also changes final fields. */
    private static void set(Object target, String name, Object value) throws ReflectiveOperationException {
        unsafe.putObject(target, unsafe.objectFieldOffset(field(target, name)), value);
    }

    private final Golden g;
    private final MainState state = new Screen();
    private Skin.SkinObjectRenderer renderer;
    private Batch batch;

    private SkinLoadGolden(Golden g) throws ReflectiveOperationException {
        this.g = g;
        batch = (Batch) unsafe.allocateInstance(Batch.class);
        batch.current = new Color(Color.WHITE);
        batch.calls = new ArrayList<>();
        renderer = (Skin.SkinObjectRenderer) unsafe.allocateInstance(Skin.SkinObjectRenderer.class);
        batch.renderer = renderer;
        set(renderer, "sprite", batch);
        set(renderer, "shaders", new ShaderProgram[6]);
        set(renderer, "color", new Color(Color.WHITE));
        set(renderer, "orgcolor", new Color());
    }

    public static void write(Golden g) {
        com.badlogic.gdx.utils.GdxNativesLoader.load();
        try (var gl = new MockTextureEnvironment()) {
            Field theUnsafe = sun.misc.Unsafe.class.getDeclaredField("theUnsafe");
            theUnsafe.setAccessible(true);
            unsafe = (sun.misc.Unsafe) theUnsafe.get(null);
            var golden = new SkinLoadGolden(g);
            for (Resolution resolution : new Resolution[] {Resolution.HD, Resolution.FULLHD})
                for (String name : SKINS) golden.skin(name, resolution);
        } catch (ReflectiveOperationException e) {
            throw new AssertionError(e);
        }
    }

    private void skin(String name, Resolution resolution) throws ReflectiveOperationException {
        Path path = root().resolve("skin/default").resolve(name).normalize();
        var config = new Config();
        config.setResolution(resolution);
        boolean lua = name.endsWith(".luaskin");
        SkinHeader header = lua ? LuaSkinLoader.loadSandboxedHeader(path) : new JSONSkinLoader().loadHeader(path);
        if (header == null) {
            g.line("skin", name, resolution.name(), "=", "null");
            return;
        }
        var options = new StringBuilder("-");
        for (var option : header.getCustomOptions()) {
            options.append(option.name).append(':').append(java.util.Arrays.toString(option.option)).append(':').append(option.def).append(';');
        }
        for (var file : header.getCustomFiles())
            options.append(file.name).append(':').append(root().relativize(Path.of(file.path))).append(':').append(file.def).append(';');
        for (var offset : header.getCustomOffsets())
            options.append(offset.name).append(':').append(offset.id).append(':').append(offset.x).append(offset.y).append(offset.w)
                    .append(offset.h).append(offset.r).append(offset.a).append(';');
        for (var number : header.getCustomNumbers())
            options.append(number.name).append(':').append(number.min).append(':').append(number.max).append(':').append(number.def).append(';');
        for (var category : header.getCustomCategories())
            options.append(category.name).append(':').append(category.items.length).append(';');
        g.line("header", name, "=", header.getSkinType().getName(), header.getName(), header.getAuthor(), options.toString());

        var loader = lua ? new LuaSkinLoader(state, config) : new JSONSkinLoader(state, config);
        var property = new SkinConfig.Property();
        // A file that is not selected is random
        var file = new SkinConfig.FilePath();
        file.name = "File";
        file.path = "parts.png";
        property.setFile(new SkinConfig.FilePath[] {file});
        Skin skin = loader.loadSkin(path, header.getSkinType(), property);
        if (skin == null) throw new AssertionError("not loaded: " + path);
        set(state, "skin", skin);
        state.timer.setMainState(null); // turns all timers off
        // The original adds the images of a character twice
        var objects = java.util.Arrays.stream(skin.getAllSkinObjects()).distinct().toArray(SkinObject[]::new);
        Object play = "-";
        if (skin instanceof PlaySkin p)
            play = p.getLoadstart() + "," + p.getLoadend() + "," + p.getPlaystart() + "," + p.getClose() + "," + p.getFinishMargin() + ","
                    + p.getJudgeregion() + "," + p.getJudgetimer() + "," + p.getNoteExpansionRate()[0] + "," + p.getNoteExpansionRate()[1];
        g.line("skin", name, resolution.name(), "=", objects.length, skin.getWidth(), skin.getHeight(), skin.getInput(), skin.getScene(),
                skin.getFadeout(), play);
        for (int i = 0; i < objects.length; i++) object(String.valueOf(i), objects[i], skin);
    }

    /** The parts of an object that is made of others, in a fixed order. */
    private void parts(String path, Object owner, String... names) throws ReflectiveOperationException {
        for (String name : names) {
            Object value = get(owner, name);
            if (value == null) continue;
            if (!value.getClass().isArray()) {
                object(path + "." + name, (SkinObject) value, null);
                continue;
            }
            for (int i = 0; i < Array.getLength(value); i++)
                if (Array.get(value, i) instanceof SkinObject part) object(path + "." + name + "." + i, part, null);
        }
    }

    private void object(String path, SkinObject object, Skin skin) throws ReflectiveOperationException {
        String type = object.getClass().getSimpleName();
        var timer = (TimerProperty) get(object, "dsttimer");
        var click = (Event) get(object, "clickevent");
        var mouse = (Rectangle) get(object, "mouseRect");
        var body = new Golden();
        body.line("object", get(object, "dstloop"), get(object, "dstblend"), get(object, "dstfilter"), get(object, "dstcenter"),
                object.getOffsetCenter(), get(object, "acc"), java.util.Arrays.stream(object.getOffsetID()).sorted().toArray(), get(object, "dstop"),
                ((Object[]) get(object, "dstdraw")).length, timer == null ? "null" : timer.getTimerId(), click != null,
                click == null ? "-" : (int) get(object, "clickeventType") > 3 ? -1 : get(object, "clickeventType"), mouse == null ? "null" : area(mouse), object.getStretch().name());
        for (var d : object.getAllDestination())
            body.line("dst", d.time, area(d.region), d.clip == null ? "null" : area(d.clip), new float[] {d.color.r, d.color.g, d.color.b, d.color.a},
                    d.angle);
        g.line("object", path, type, "=", ChartDump.hash(body.text()));
        switch (type) {
        case "SkinJudge" -> parts(path, object, "judge", "count");
        case "SkinBar" -> parts(path, object, "barimageon", "barimageoff", "trophy", "text", "barlevel", "label", "graph", "lamp", "mylamp", "rivallamp");
        case "SkinNote" -> {
            var play = (PlaySkin) skin;
            Object[] lanes = (Object[]) get(object, "lanes");
            for (int i = 0; i < lanes.length; i++) {
                var sources = new StringBuilder();
                source(sources, get(lanes[i], "note"));
                for (Object source : (Object[]) get(lanes[i], "longnote")) source(sources, source);
                source(sources, get(lanes[i], "minenote"));
                g.line("lane", i, "=", area(((SkinObject) lanes[i]).getAllDestination()[0].region), get(lanes[i], "scale"), get(lanes[i], "dstnote2"),
                        sources.toString());
            }
            for (var group : play.getLaneGroupRegion()) g.line("group", "=", area(group));
            parts(path, play, "line", "time", "bpm", "stop");
        }
        default -> { }
        }
        draws(object);
    }

    private void source(StringBuilder out, Object source) {
        var image = source == null ? null : ((SkinSource) source).getImage(0, state);
        out.append(image == null ? "null" : image.getRegionX() + "," + image.getRegionY() + "," + image.getRegionWidth() + "," + image.getRegionHeight());
        out.append(';');
    }

    private static float[] area(Rectangle r) { return new float[] {r.x, r.y, r.width, r.height}; }

    private void draws(SkinObject object) throws ReflectiveOperationException {
        String type = object.getClass().getSimpleName();
        if (!List.of("SkinImage", "SkinNumber", "SkinFloat", "SkinSlider", "SkinGraph").contains(type)) return;
        set(object, "dstdraw", new BooleanProperty[0]);
        set(object, "dsttimer", null);
        set(object, "mouseRect", null);
        var body = new Golden();
        int drawn = 0;
        for (int i = 0; i < TIMES.length; i++) {
            int number = new int[] {7, -123, 0, 98765}[i];
            float rate = new float[] {0.25f, 1, 0, 0.7f}[i];
            if (get(object, "ref") != null) {
                Object value = switch (type) {
                case "SkinImage" -> (IntegerProperty) state -> number & 1;
                case "SkinNumber" -> (IntegerProperty) state -> number;
                default -> (FloatProperty) state -> rate;
                };
                set(object, "ref", value);
            }
            batch.calls.clear();
            try {
                object.prepare(TIMES[i], state);
                if (object.draw) object.draw(renderer);
            } catch (RuntimeException e) {
                continue; // needs a real screen
            }
            drawn |= 1 << i;
            body.line("draw", TIMES[i]);
            for (Object[] call : batch.calls) body.line(call);
        }
        g.line("draws", drawn, "=", ChartDump.hash(body.text()));
    }
}
