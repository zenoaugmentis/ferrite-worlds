// Headless vanilla 1.7.10 overworld, using the server jar's own generator.
//
// Subclasses World (ahb) and caches chunks the way ChunkProviderServer (ms)
// does while the spawn point is being prepared: a missing chunk is generated,
// stored, then Chunk.populateChunk runs. That calls populate on this chunk
// and the three chunks to the northwest once their southeast neighbours exist.
// During populate, getChunk generates any chunk that is not loaded yet.
//
//   javac --release 8 -encoding UTF-8 -cp minecraft_server.1.7.10.jar -d out tools/Oracle1710.java
//   java -cp out;minecraft_server.1.7.10.jar Oracle1710 raw 12345 0 0 2 2 dump.bin
//   java -cp out;minecraft_server.1.7.10.jar Oracle1710 pop 12345 0 0 4 4 1 dump.bin
//
// pop's last number is map features (1 = structures on, the vanilla default).
// The file is little-endian records of chunks whose terrain was populated
// (raw mode writes every generated chunk and leaves that flag 0):
//   cx:i32 cz:i32 populated:u8
//   65536 big-endian u16 block ids, then 65536 metadata bytes,
//   both in provideChunk order: index = (x * 16 + z) * 256 + y.
//   Then 256 biome ids in the chunk's own order (z * 16 + x).

import java.io.DataOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.util.Collections;
import java.util.HashMap;
import java.util.List;
import java.util.Map;

public class Oracle1710 extends ahb {
    Store store;

    Oracle1710(azc save, ahj settings) {
        super(save, "oracle", settings, aqo.a(0), new qi());
    }

    protected apu j() {
        aqz generator = (aqz) this.t.c();
        this.store = new Store(generator);
        return this.store;
    }

    protected int p() {
        return 10;
    }

    public sa a(int id) {
        return null;
    }

    public static void main(String[] args) {
        try {
            run(args);
        } catch (Throwable error) {
            error.printStackTrace(System.out);
            System.exit(1);
        }
    }

    static void run(String[] args) throws Exception {
        if (args.length < 7) {
            System.out.println("usage: Oracle1710 raw|pop <seed> <cx> <cz> <countX> <countZ> <structures 0|1> <out>");
            System.out.println("       structures is ignored for raw and may be omitted");
            System.exit(2);
        }
        Class.forName("kl").getMethod("b").invoke(null);
        String mode = args[0];
        long seed = Long.parseLong(args[1]);
        int cx = Integer.parseInt(args[2]);
        int cz = Integer.parseInt(args[3]);
        int countX = Integer.parseInt(args[4]);
        int countZ = Integer.parseInt(args[5]);
        boolean structures = true;
        String outPath;
        if (mode.equals("raw")) {
            outPath = args[6];
        } else {
            structures = !args[6].equals("0");
            outPath = args[7];
        }
        System.out.println("desert " + idOf(ahu.q) + " desertHills " + idOf(ahu.F));
        File dir = new File("target/oracle-world");
        dir.mkdirs();
        ahj settings = new ahj(seed, ahk.b, structures, false, ahm.b);
        Oracle1710 world = new Oracle1710(new ayq(dir, "oracle", false), settings);
        world.y = true;
        world.store.loadOnProvide = true;
        long started = System.currentTimeMillis();
        if (mode.equals("raw")) {
            for (int z = 0; z < countZ; z++) {
                for (int x = 0; x < countX; x++) {
                    world.store.generate(cx + x, cz + z);
                }
            }
        } else if (mode.equals("pop")) {
            // Same loops as a rectangular load with x in the outer loop:
            // populate of (x, z) happens while (x + 1, z + 1) is loaded.
            for (int x = 0; x < countX; x++) {
                for (int z = 0; z < countZ; z++) {
                    world.store.load(cx + x, cz + z);
                }
            }
        } else {
            throw new IllegalArgumentException(mode);
        }
        int written = 0;
        int populated = 0;
        DataOutputStream out = new DataOutputStream(new FileOutputStream(outPath));
        for (int z = 0; z < countZ; z++) {
            for (int x = 0; x < countX; x++) {
                int chunkX = cx + x;
                int chunkZ = cz + z;
                if (!world.store.exists(chunkX, chunkZ)) {
                    continue;
                }
                apx chunk = world.store.cached(chunkX, chunkZ);
                if (chunk.k) {
                    populated++;
                }
                out.writeInt(chunkX);
                out.writeInt(chunkZ);
                out.writeByte(chunk.k ? 1 : 0);
                for (int lx = 0; lx < 16; lx++) {
                    for (int lz = 0; lz < 16; lz++) {
                        for (int y = 0; y < 256; y++) {
                            int wx = chunkX * 16 + lx;
                            int wz = chunkZ * 16 + lz;
                            int id = aji.b(world.a(wx, y, wz));
                            out.writeShort(id);
                            out.writeByte(world.e(wx, y, wz));
                        }
                    }
                }
                byte[] biomes = chunk.m();
                out.write(biomes, 0, 256);
                written++;
            }
        }
        out.close();
        System.out.println(
            "wrote " + written + " chunks, populated " + populated
                + " in " + (System.currentTimeMillis() - started) + " ms -> " + outPath);
    }

    static int idOf(ahu biome) {
        try {
            return biome.getClass().getField("ay").getInt(biome);
        } catch (ReflectiveOperationException first) {
            try {
                return biome.getClass().getField("az").getInt(biome);
            } catch (ReflectiveOperationException second) {
                return -1;
            }
        }
    }

    /** ChunkProviderServer's load/provide/populate, without the disk or the empty chunk. */
    static final class Store implements apu {
        final aqz generator;
        final Map<Long, apx> chunks = new HashMap<Long, apx>();
        boolean loadOnProvide = true;

        Store(aqz generator) {
            this.generator = generator;
        }

        static long key(int x, int z) {
            return (x & 0xffffffffL) | ((z & 0xffffffffL) << 32);
        }

        boolean exists(int x, int z) {
            return this.chunks.containsKey(key(x, z));
        }

        apx cached(int x, int z) {
            return this.chunks.get(key(x, z));
        }

        void generate(int x, int z) {
            long key = key(x, z);
            if (!this.chunks.containsKey(key)) {
                this.chunks.put(key, this.generator.d(x, z));
            }
        }

        /** ChunkProviderServer.loadChunk: generate, remember, then populateChunk. */
        apx load(int x, int z) {
            long key = key(x, z);
            apx chunk = this.chunks.get(key);
            if (chunk == null) {
                chunk = this.generator.d(x, z);
                this.chunks.put(key, chunk);
                chunk.c();
                chunk.a(this, this, x, z);
            }
            return chunk;
        }

        public boolean a(int x, int z) {
            return this.chunks.containsKey(key(x, z));
        }

        public apx c(int x, int z) {
            return this.load(x, z);
        }

        public apx d(int x, int z) {
            apx chunk = this.chunks.get(key(x, z));
            if (chunk != null) {
                return chunk;
            }
            if (this.loadOnProvide) {
                return this.load(x, z);
            }
            throw new IllegalStateException("missing chunk " + x + "," + z);
        }

        public void a(apu provider, int x, int z) {
            apx chunk = this.d(x, z);
            if (!chunk.k) {
                chunk.p();
                this.generator.a(provider, x, z);
                chunk.e();
            }
        }

        public boolean a(boolean save, qk progress) {
            return false;
        }

        public void c() {}

        public boolean d() {
            return false;
        }

        public boolean e() {
            return true;
        }

        public String f() {
            return "oracle";
        }

        public List a(sx kind, int x, int y, int z) {
            return Collections.emptyList();
        }

        public agt a(ahb world, String name, int x, int y, int z) {
            return this.generator.a(world, name, x, y, z);
        }

        public int g() {
            return 0;
        }

        public void e(int x, int z) {
            this.generator.e(x, z);
        }
    }
}
