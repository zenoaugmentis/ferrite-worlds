import java.util.Arrays;
import java.util.HashMap;

/** Java 8 HashMap values() order for the enchantment ids a dungeon book inserts. */
public final class DumpMap1710 {
    private DumpMap1710() {}

    static void dump(String name, int[] ids) {
        HashMap<Integer, Integer> map = new HashMap<Integer, Integer>();
        for (int id : ids) {
            map.put(id, id);
        }
        StringBuilder line = new StringBuilder(name);
        for (Integer value : map.values()) {
            line.append(' ').append(value);
        }
        System.out.println(line);
    }

    public static void main(String[] args) {
        int[] all = {
            0, 1, 2, 3, 4, 5, 6, 7, 16, 17, 18, 19, 20, 21, 32, 33, 34, 35, 48, 49, 50, 51, 61, 62
        };
        dump("all", all);
        dump("first13", Arrays.copyOf(all, 13));
        dump("first20", Arrays.copyOf(all, 20));
    }
}
