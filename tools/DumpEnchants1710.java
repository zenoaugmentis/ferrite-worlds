// Enchantment table of the 1.7.10 server jar: id, weight, max level,
// min/max enchantability at each level. Used by dungeon chest books (D12).
//
//   javac --release 8 -cp minecraft_server.1.7.10.jar -d out tools/DumpEnchants1710.java
//   java -cp out;minecraft_server.1.7.10.jar DumpEnchants1710

public class DumpEnchants1710 {
    public static void main(String[] args) throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        adb book = ade.aG;
        System.out.println("bookEnchantability " + book.c());
        aft[] all = aft.b;
        for (int i = 0; i < all.length; i++) {
            aft enchantment = all[i];
            if (enchantment == null) {
                continue;
            }
            StringBuilder levels = new StringBuilder();
            int max = enchantment.b();
            for (int level = 1; level <= max; level++) {
                levels.append(" ").append(enchantment.a(level)).append("/").append(enchantment.b(level));
            }
            System.out.println(i + " weight " + enchantment.c() + " max " + max + levels);
        }
        for (int i = 0; i < all.length; i++) {
            if (all[i] == null) {
                continue;
            }
            for (int j = 0; j < all.length; j++) {
                if (i != j && all[j] != null && !all[i].a(all[j])) {
                    System.out.println("conflict " + i + " " + j);
                }
            }
        }
    }
}
