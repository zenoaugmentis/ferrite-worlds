// Writes the block properties of the vanilla 1.7.10 server jar as TSV.
//
// The jar is obfuscated; the names below are its 1.7.10 names, and the
// fields were identified by their MCP declaration order and checked against
// known values (stone hardness 1.5, obsidian 50, bedrock -1, glass opacity 0,
// glowstone light 15, water replaceable, rock needs a tool).
//
//   javac -d out tools/ExtractBlocks1710.java
//   java -cp out;minecraft_server.1.7.10.jar ExtractBlocks1710 > blocks.tsv
//
// Columns: id, name, hardness, opacity, light, tool_not_required,
// replaceable, solid, liquid, opaque_cube, container, activatable, item.
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.Locale;

public class ExtractBlocks1710 {
    public static void main(String[] args) throws Exception {
        Class<?> block = Class.forName("aji");
        Class<?> material = Class.forName("awt");
        Class<?> item = Class.forName("adb");
        Class<?> registry = Class.forName("cw");
        Class<?> world = Class.forName("ahb");
        Class<?> player = Class.forName("yz");

        block.getMethod("p").invoke(null);  // Block.registerBlocks
        item.getMethod("l").invoke(null);   // Item.registerItems

        Object blocks = block.getField("c").get(null);
        Method nameOf = registry.getMethod("c", Object.class);
        Method byId = block.getMethod("e", int.class);
        Method idOf = block.getMethod("b", block);
        Method itemOf = item.getMethod("a", block);
        Method opaqueCube = block.getMethod("c");

        Field opacity = field(block, "r");
        Field light = field(block, "t");
        Field hardness = field(block, "v");
        Field container = field(block, "A");
        Field materialField = field(block, "J");
        Field requiresNoTool = field(material, "M");
        Field replaceable = field(material, "J");
        Method solid = material.getMethod("a");
        Method liquid = material.getMethod("d");

        Class<?>[] activated = {world, int.class, int.class, int.class, player, int.class,
                float.class, float.class, float.class};

        Object air = byId.invoke(null, 0);
        System.out.println("id\tname\thardness\topacity\tlight\ttool_not_required\treplaceable"
                + "\tsolid\tliquid\topaque_cube\tcontainer\tactivatable\titem");
        for (int id = 0; id < 4096; id++) {
            Object b = byId.invoke(null, id);
            if (b == null || (id != 0 && b == air) || (int) idOf.invoke(null, b) != id) {
                continue;
            }
            Object m = materialField.get(b);
            boolean activatable = false;
            for (Class<?> c = b.getClass(); c != block; c = c.getSuperclass()) {
                try {
                    c.getDeclaredMethod("a", activated);
                    activatable = true;
                    break;
                } catch (NoSuchMethodException ignored) {
                }
            }
            System.out.println(String.join("\t",
                    Integer.toString(id),
                    String.valueOf(nameOf.invoke(blocks, b)),
                    String.format(Locale.ROOT, "%s", hardness.getFloat(b)),
                    Integer.toString(opacity.getInt(b)),
                    Integer.toString(light.getInt(b)),
                    bit(requiresNoTool.getBoolean(m)),
                    bit(replaceable.getBoolean(m)),
                    bit((boolean) solid.invoke(m)),
                    bit((boolean) liquid.invoke(m)),
                    bit((boolean) opaqueCube.invoke(b)),
                    bit(container.getBoolean(b)),
                    bit(activatable),
                    bit(itemOf.invoke(null, b) != null)));
        }
    }

    static Field field(Class<?> c, String name) throws NoSuchFieldException {
        Field f = c.getDeclaredField(name);
        f.setAccessible(true);
        return f;
    }

    static String bit(boolean value) {
        return value ? "1" : "0";
    }
}
