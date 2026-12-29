// One standard ore pass of vanilla 1.7.10, using the server jar's MathHelper
// (`qh`), so Ferrite's ore veins can be checked against it (D12).
//
// The draws match BiomeDecorator.generateOres / WorldGenMinable. Lakes,
// dungeons and structures, which run before this in
// ChunkProviderGenerate.populate, are not included: the random here is the
// one decorate() receives.
//
//   javac -cp minecraft_server.1.7.10.jar tools/DumpOres1710.java
//   java -cp tools;minecraft_server.1.7.10.jar DumpOres1710

import java.util.Random;

public class DumpOres1710 {
    static final long FNV_OFFSET = 0xcbf29ce484222325L;
    static final long FNV_PRIME = 0x100000001b3L;

    static long hash = FNV_OFFSET;
    static int placed;

    static void mix(int value) {
        hash ^= value & 0xffffffffL;
        hash *= FNV_PRIME;
    }

    static void place(int x, int y, int z, int id) {
        if (y < 0 || y > 255) return;
        placed++;
        mix(x);
        mix(y);
        mix(z);
        mix(id);
    }

    static void vein(Random random, int x, int y, int z, int id, int size) {
        float angle = random.nextFloat() * (float) Math.PI;
        double x0 = (float) (x + 8) + qh.a(angle) * (float) size / 8.0f;
        double x1 = (float) (x + 8) - qh.a(angle) * (float) size / 8.0f;
        double z0 = (float) (z + 8) + qh.b(angle) * (float) size / 8.0f;
        double z1 = (float) (z + 8) - qh.b(angle) * (float) size / 8.0f;
        double y0 = y + random.nextInt(3) - 2;
        double y1 = y + random.nextInt(3) - 2;
        for (int step = 0; step <= size; step++) {
            double t = (double) step / (double) size;
            double cx = x0 + (x1 - x0) * t;
            double cy = y0 + (y1 - y0) * t;
            double cz = z0 + (z1 - z0) * t;
            double wobble = random.nextDouble() * (double) size / 16.0;
            float sine = qh.a((float) step * (float) Math.PI / (float) size);
            double radius = (double) (sine + 1.0f) * wobble + 1.0;
            int minX = qh.c(cx - radius / 2.0);
            int minY = qh.c(cy - radius / 2.0);
            int minZ = qh.c(cz - radius / 2.0);
            int maxX = qh.c(cx + radius / 2.0);
            int maxY = qh.c(cy + radius / 2.0);
            int maxZ = qh.c(cz + radius / 2.0);
            for (int bx = minX; bx <= maxX; bx++) {
                double sx = (bx + 0.5 - cx) / (radius / 2.0);
                if (sx * sx >= 1.0) continue;
                for (int by = minY; by <= maxY; by++) {
                    double sy = (by + 0.5 - cy) / (radius / 2.0);
                    if (sx * sx + sy * sy >= 1.0) continue;
                    for (int bz = minZ; bz <= maxZ; bz++) {
                        double sz = (bz + 0.5 - cz) / (radius / 2.0);
                        if (sx * sx + sy * sy + sz * sz < 1.0) place(bx, by, bz, id);
                    }
                }
            }
        }
    }

    static void ore(Random random, int count, int id, int size, int minY, int maxY, int originX, int originZ) {
        for (int i = 0; i < count; i++) {
            int x = originX + random.nextInt(16);
            int y = random.nextInt(maxY - minY) + minY;
            int z = originZ + random.nextInt(16);
            vein(random, x, y, z, id, size);
        }
    }

    static void lapis(Random random, int originX, int originZ) {
        int x = originX + random.nextInt(16);
        int y = random.nextInt(16) + random.nextInt(16);
        int z = originZ + random.nextInt(16);
        vein(random, x, y, z, 21, 6);
    }

    static Random decoration(long seed, int cx, int cz) {
        Random random = new Random(seed);
        long a = random.nextLong() / 2L * 2L + 1L;
        long b = random.nextLong() / 2L * 2L + 1L;
        random.setSeed((long) cx * a + (long) cz * b ^ seed);
        return random;
    }

    public static void main(String[] args) {
        Random seeded = decoration(12345L, 3, -2);
        System.out.println("first " + seeded.nextInt());

        Random veinRandom = new Random(1L);
        vein(veinRandom, 8, 16, 8, 56, 7);
        System.out.println("vein " + placed + " " + Long.toUnsignedString(hash));

        placed = 0;
        hash = FNV_OFFSET;
        Random ores = decoration(12345L, 0, 0);
        int x = 0;
        int z = 0;
        ore(ores, 20, 3, 32, 0, 256, x, z);
        ore(ores, 10, 13, 32, 0, 256, x, z);
        ore(ores, 20, 16, 16, 0, 128, x, z);
        ore(ores, 20, 15, 8, 0, 64, x, z);
        ore(ores, 2, 14, 8, 0, 32, x, z);
        ore(ores, 8, 73, 7, 0, 16, x, z);
        ore(ores, 1, 56, 7, 0, 16, x, z);
        lapis(ores, x, z);
        System.out.println("ores " + placed + " " + Long.toUnsignedString(hash));
    }
}
