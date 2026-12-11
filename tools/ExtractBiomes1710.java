// Writes the Overworld biomes of the vanilla 1.7.10 server jar as TSV (D12).
//
// The jar is obfuscated; the names below are its 1.7.10 names, matched to
// MCP names with the MCP 1.7.10 mappings (joined.srg, stable 12) and checked
// against known values (plains 0.125/0.05 at 0.8, desert sand at 2.0,
// mutated biomes 128 above their base, mega spruce taiga hills = 161 = 160).
//
//   javac -d out tools/ExtractBiomes1710.java
//   java -cp out;minecraft_server.1.7.10.jar ExtractBiomes1710 > biomes.tsv
//
// Columns:
//   id, name;
//   kind: the biome's class (ocean, plains, desert, hills, forest,
//     forest_birch_m (BiomeGenForest$1), forest_m (BiomeGenForest$2), taiga,
//     swamp, river, hell, end, snow, mushroom, beach, jungle, stone_beach,
//     savanna, savanna_m, mesa, mutated);
//   same_as: the first ID with the same getBiomeClass (BiomeGenBase.isEqualTo);
//   base: the base biome of a BiomeGenMutated, or -;
//   variant: forest/taiga type, hills mode, snow spikes, jungle edge,
//     plains sunflowers, mesa bryce*2 + forest;
//   min_height, max_height, temperature, rainfall (Float.toString);
//   snow, rain (enableSnow, enableRain); top, top_meta, filler (block IDs);
//   temp: getTempCategory (OCEAN, COLD, MEDIUM, WARM);
//   the decorator's counts: waterlily, trees, flowers, grass, dead_bush,
//     mushrooms, reeds, cacti, sand, sand2, clay, big_mushrooms, lakes;
//   object: the first ID registered with the same object (161 is 160).
import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.util.HashMap;
import java.util.IdentityHashMap;
import java.util.Map;

public class ExtractBiomes1710 {
    public static void main(String[] args) throws Exception {
        Class.forName("kl").getMethod("b").invoke(null); // Bootstrap.register
        Class<?> base = Class.forName("ahu");
        Class<?> block = Class.forName("aji");
        Method idOf = block.getMethod("b", block);
        Object[] biomes = (Object[]) base.getMethod("n").invoke(null); // getBiomeGenArray
        Method biomeClass = base.getMethod("l");
        Method tempCategory = base.getMethod("m");

        Map<String, String> kinds = new HashMap<>();
        String[][] names = {
            {"aio", "ocean"}, {"aip", "plains"}, {"aic", "desert"}, {"aid", "hills"},
            {"aif", "forest"}, {"aig", "forest_birch_m"}, {"aih", "forest_m"}, {"aiw", "taiga"},
            {"aiv", "swamp"}, {"air", "river"}, {"aii", "hell"}, {"aix", "end"}, {"aij", "snow"},
            {"aim", "mushroom"}, {"aht", "beach"}, {"aik", "jungle"}, {"aiu", "stone_beach"},
            {"ais", "savanna"}, {"ait", "savanna_m"}, {"ail", "mesa"}, {"ain", "mutated"},
        };
        for (String[] n : names) kinds.put(n[0], n[1]);

        StringBuilder out = new StringBuilder("id\tname\tkind\tsame_as\tbase\tvariant\tmin_height\tmax_height"
            + "\ttemperature\trainfall\tsnow\train\ttop\ttop_meta\tfiller\ttemp\twaterlily\ttrees\tflowers"
            + "\tgrass\tdead_bush\tmushrooms\treeds\tcacti\tsand\tsand2\tclay\tbig_mushrooms\tlakes\tobject\n");
        Map<Class<?>, Integer> firstOfClass = new HashMap<>();
        Map<Object, Integer> firstObject = new IdentityHashMap<>();
        for (int id = 0; id < 256; id++) {
            Object b = biomes[id];
            if (b == null) continue;
            Class<?> family = (Class<?>) biomeClass.invoke(b);
            firstOfClass.putIfAbsent(family, id);
            firstObject.putIfAbsent(b, id);
            String kind = kinds.get(b.getClass().getName());
            Object baseBiome = kind.equals("mutated") || kind.equals("forest_birch_m") || kind.equals("forest_m")
                || kind.equals("savanna_m") ? get(Class.forName("ain"), b, "aD") : null;
            Object decorator = get(base, b, "ar");
            Class<?> dec = Class.forName("aia");
            out.append(id).append('\t').append(get(base, b, "af"))
                .append('\t').append(kind)
                .append('\t').append(firstOfClass.get(family))
                .append('\t').append(baseBiome == null ? "-" : String.valueOf(get(base, baseBiome, "ay")))
                .append('\t').append(variant(b, kind))
                .append('\t').append(get(base, b, "am")).append('\t').append(get(base, b, "an"))
                .append('\t').append(get(base, b, "ao")).append('\t').append(get(base, b, "ap"))
                .append('\t').append(flag(get(base, b, "aw"))).append('\t').append(flag(get(base, b, "ax")))
                .append('\t').append(idOf.invoke(null, get(base, b, "ai")))
                .append('\t').append(get(base, b, "aj"))
                .append('\t').append(idOf.invoke(null, get(base, b, "ak")))
                .append('\t').append(tempCategory.invoke(b));
            for (String f : new String[]{"w", "x", "y", "z", "A", "B", "C", "D", "E", "F", "G", "H"}) {
                out.append('\t').append(get(dec, decorator, f));
            }
            out.append('\t').append(flag(get(dec, decorator, "I")));
            out.append('\t').append(firstObject.get(b)).append('\n');
        }
        System.out.print(out);
    }

    static String variant(Object b, String kind) throws Exception {
        switch (kind) {
            case "forest": return String.valueOf(get(Class.forName("aif"), b, "aF"));
            case "taiga": return String.valueOf(get(Class.forName("aiw"), b, "aH"));
            case "hills": return String.valueOf(get(Class.forName("aid"), b, "aH"));
            case "snow": return flag(get(Class.forName("aij"), b, "aC"));
            case "jungle": return flag(get(Class.forName("aik"), b, "aC"));
            case "plains": return flag(get(Class.forName("aip"), b, "aC"));
            case "mesa": {
                Class<?> mesa = Class.forName("ail");
                return String.valueOf(2 * Integer.parseInt(flag(get(mesa, b, "aH")))
                    + Integer.parseInt(flag(get(mesa, b, "aI"))));
            }
            default: return "0";
        }
    }

    static String flag(Object value) {
        return Boolean.TRUE.equals(value) ? "1" : "0";
    }

    static Object get(Class<?> owner, Object target, String name) throws Exception {
        Field f = owner.getDeclaredField(name);
        f.setAccessible(true);
        return f.get(target);
    }
}
