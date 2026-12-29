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
//   java -cp out;minecraft_server.1.7.10.jar Oracle1710 isolated 12345 0 0 1 1 1 dump.bin
//
//   java -cp out;minecraft_server.1.7.10.jar Oracle1710 mines 96 layouts.txt 12345 1 -42 9223372036854775807
//   java -cp out;minecraft_server.1.7.10.jar Oracle1710 mine 12345 21 -5 4 4 1 mine.bin
//
//   java -cp out;minecraft_server.1.7.10.jar Oracle1710 pyramid 12345 -74 -75 2 2 1 pyramid.bin
//   java -cp out;minecraft_server.1.7.10.jar Oracle1710 village 12345 79 -81 5 5 1 village.bin
//   java -cp out;minecraft_server.1.7.10.jar Oracle1710 jungle 1 46 3 1 1 1 jungle.bin
// mines exports start coordinates and ordered component boxes. mine places
// only mineshafts, recording the next random long for each population square
// in a separate .rng file, in big-endian x-outer, z-inner order.
// pop and isolated's last number is map features (1 = structures on). Isolated
// pre-generates a six-chunk raw halo and populates a radius-four square in the
// same canonical x-outer, z-inner order as Ferrite's scratch computation.
// The big-endian file starts with this self-describing header:
//   "FWORACLE", format:u16, mode:u8, structures:u8, seed:i64,
//   originCx:i32, originCz:i32, countX:i32, countZ:i32,
//   recordCount:u32, recordBytes:u32,
//   generator:u8+utf8, version:u8+utf8, jarSha1:u8+utf8.
// Records contain chunks whose terrain was populated (raw mode writes every
// generated chunk and leaves that flag 0):
//   cx:i32 cz:i32 populated:u8
//   65536 cells of id:u16 meta:u8, in provideChunk order:
//   index = (x * 16 + z) * 256 + y.
//   Then 256 biome ids (u8) and 256 HeightMap entries (i32), both z * 16 + x.

import java.io.DataOutputStream;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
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
            System.exit(0);
        } catch (Throwable error) {
            error.printStackTrace(System.out);
            System.exit(1);
        }
    }

    static void run(String[] args) throws Exception {
        if (args.length == 1 && args[0].equals("animals")) {
            animalCases();
            return;
        }
        if (args.length == 1 && args[0].equals("rails")) {
            railCases();
            return;
        }
        if (args.length == 1 && args[0].equals("dungeons")) {
            dungeons();
            return;
        }
        if (args.length >= 4 && (args[0].equals("starts") || args[0].equals("mines") || args[0].equals("villages") || args[0].equals("strongholds"))) {
            starts(args);
            return;
        }
        if (args.length == 1 && args[0].equals("big-oak")) {
            bigOak();
            return;
        }
        if (args.length == 6 && args[0].equals("temples")) {
            temples(args);
            return;
        }
        if (args.length == 3 && args[0].equals("biomeSamples")) {
            biomeSamples(args);
            return;
        }
        if (args.length == 5 && args[0].equals("locate")) {
            locate(args);
            return;
        }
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
        if (countX <= 0 || countZ <= 0) {
            throw new IllegalArgumentException("area dimensions must be positive");
        }
        Math.multiplyExact(countX, countZ);
        boolean structures = true;
        String outPath;
        if (mode.equals("raw")) {
            outPath = args[6];
        } else {
            structures = !args[6].equals("0");
            outPath = args[7];
        }
        System.out.println("desert " + idOf(ahu.q) + " desertHills " + idOf(ahu.F));
        if (System.getenv("FERRITE_DEBUG_STRUCTURE") != null) {
            System.out.println("blocks f=" + aji.b(ajn.f) + " r=" + aji.b(ajn.r) + " aJ=" + aji.b(ajn.aJ)
                    + " bL=" + aji.b(ajn.bL) + " ai=" + aji.b(ajn.ai) + " bp=" + aji.b(ajn.bp)
                    + " ad=" + aji.b(ajn.ad) + " bF=" + aji.b(ajn.bF));
        }
        Path dir = Files.createTempDirectory("ferrite-oracle-");
        ahj settings = new ahj(seed, ahk.b, structures, false, ahm.b);
        Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "oracle", false), settings);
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
        } else if (mode.equals("village") || mode.equals("portal") || mode.equals("passages") || mode.equals("stairs") || mode.equals("stronghold")) {
            if (!structures || countX % 2 == 0 || countZ % 2 == 0)
                throw new IllegalArgumentException("Expected an odd window centered on the village start");
            world.store.loadOnProvide = false;
            for (int x = -2; x < countX+2; x++)
                for (int z = -2; z < countZ+2; z++)
                    world.store.raw(cx+x, cz+z);
            int sx = cx + countX/2, sz = cz + countZ/2;
            ave generator = (mode.equals("portal") || mode.equals("passages") || mode.equals("stairs") || mode.equals("stronghold")) ? new aug() : new avn();
            generator.c = world;
            generator.b.setSeed(seed);
            generator.b.setSeed(sx * generator.b.nextLong() ^ sz * generator.b.nextLong() ^ seed);
            generator.b.nextInt();
            if (!generator.a(sx, sz)) throw new IllegalArgumentException("Missing village start");
            avm village = generator.b(sx, sz);
            if(mode.equals("portal")){java.util.Iterator it=village.a.iterator();while(it.hasNext())if(!"SHPR".equals(avi.a((avk)it.next())))it.remove();if(village.a.size()!=1)throw new AssertionError();}
            if(mode.equals("passages")){java.util.Iterator it=village.a.iterator();while(it.hasNext()){String id=avi.a((avk)it.next());if(!"SHS".equals(id)&&!"SHLT".equals(id)&&!"SHFC".equals(id))it.remove();}if(village.a.isEmpty())throw new AssertionError("Rejected passages");}
            if(mode.equals("stairs")){java.util.Iterator it=village.a.iterator();while(it.hasNext()){String id=avi.a((avk)it.next());if(!"SHStart".equals(id)&&!"SHSD".equals(id)&&!"SHSSD".equals(id)&&!"SH5C".equals(id)&&!"SHPH".equals(id))it.remove();}if(village.a.isEmpty())throw new AssertionError("Rejected stairs");}
            if (!village.d()) throw new IllegalArgumentException("Rejected village");
            java.util.Random rng = new java.util.Random(seed);
            long mx = rng.nextLong() / 2 * 2 + 1;
            long mz = rng.nextLong() / 2 * 2 + 1;
            try (DataOutputStream trace = new DataOutputStream(new FileOutputStream(outPath + ".rng"))) {
                for (int x = cx-1; x < cx+countX; x++) {
                    for (int z = cz-1; z < cz+countZ; z++) {
                        rng.setSeed((x * mx + z * mz) ^ seed);
                        village.a(world, rng, new asv(x*16+8, 0, z*16+8, x*16+23, 255, z*16+23));
                        trace.writeLong(rng.nextLong());
                    }
                }
            }
        } else if (mode.equals("mine") || mode.equals("pyramid") || mode.equals("jungle")) {
            boolean temple = !mode.equals("mine");
            if (!structures) throw new IllegalArgumentException(mode + " requires enabled structures");
            world.store.loadOnProvide = false;
            for (int x = -2; x < countX+2; x++)
                for (int z = -2; z < countZ+2; z++)
                    world.store.raw(cx+x, cz+z);
            java.lang.reflect.Field field = aqz.class.getDeclaredField(temple ? "x" : "w");
            field.setAccessible(true);
            ave generator = (ave)field.get(world.store.generator);
            java.util.Random rng = new java.util.Random(seed);
            long mx = rng.nextLong() / 2 * 2 + 1;
            long mz = rng.nextLong() / 2 * 2 + 1;
            try (java.io.DataOutputStream trace = new DataOutputStream(new FileOutputStream(outPath + ".rng"))) {
                for (int x = cx-1; x < cx+countX; x++) {
                    for (int z = cz-1; z < cz+countZ; z++) {
                        rng.setSeed((x * mx + z * mz) ^ seed);
                        generator.a(world, rng, x, z);
                        trace.writeLong(rng.nextLong());
                    }
                }
            }
            if (mode.equals("mine")) {
                // Entity UUIDs are random in Java. Compare position and inventory instead.
                java.util.List<String> carts = new java.util.ArrayList<>();
                for (Object entity : world.e) {
                    dh tag = new dh();
                    if (!((sa)entity).d(tag) || !"MinecartChest".equals(tag.j("id"))) continue;
                    dq pos = tag.c("Pos", 6);
                    StringBuilder row = new StringBuilder("cart");
                    for (int i = 0; i < 3; i++) row.append(" ").append(pos.d(i));
                    appendItems(row, tag);
                    carts.add(row.toString());
                }
                java.util.Collections.sort(carts);
                Files.write(java.nio.file.Paths.get(outPath + ".carts"), carts, java.nio.charset.StandardCharsets.UTF_8);
            }
        } else if (mode.equals("isolated")) {
            if (countX != 1 || countZ != 1) {
                throw new IllegalArgumentException("isolated mode dumps exactly one chunk");
            }
            for (int x = -6; x <= 6; x++) {
                for (int z = -6; z <= 6; z++) {
                    world.store.raw(cx + x, cz + z);
                }
            }
            for (int x = -4; x <= 4; x++) {
                for (int z = -4; z <= 4; z++) {
                    world.store.populate(cx + x, cz + z);
                }
            }
        } else {
            throw new IllegalArgumentException(mode);
        }
        if (mode.equals("village") || mode.equals("isolated")) {
            java.util.List<String> villagers = new java.util.ArrayList<>();
            for (Object entity : world.e) {
                dh tag = new dh();
                if (!((sa)entity).d(tag) || !"Villager".equals(tag.j("id"))) continue;
                dq pos = tag.c("Pos", 6);
                int wx = (int)Math.floor(pos.d(0) / 16.0);
                int wz = (int)Math.floor(pos.d(2) / 16.0);
                if (wx < cx || wx >= cx + countX || wz < cz || wz >= cz + countZ) continue;
                StringBuilder row = new StringBuilder("Villager");
                for (int i = 0; i < 3; i++) row.append(" ").append(Double.toString(pos.d(i)));
                row.append(" ").append(tag.f("Profession"));
                row.append(" ").append(tag.f("Age"));
                row.append(" ").append(tag.f("Health"));
                row.append(" ").append(tag.f("Riches"));
                villagers.add(row.toString());
                if (System.getenv("FERRITE_DEBUG_VILLAGER") != null) {
                    System.out.println(tag);
                }
            }
            java.util.Collections.sort(villagers);
            Files.write(java.nio.file.Paths.get(outPath + ".villagers"), villagers, java.nio.charset.StandardCharsets.UTF_8);
        }
        if (mode.equals("isolated")) {
            java.util.List<String> witches = new java.util.ArrayList<>();
            for (Object entity : world.e) {
                dh tag = new dh();
                if (!((sa)entity).d(tag) || !"Witch".equals(tag.j("id"))) continue;
                dq pos = tag.c("Pos", 6);
                int wx = (int)Math.floor(pos.d(0));
                int wz = (int)Math.floor(pos.d(2));
                if ((wx >> 4) != cx || (wz >> 4) != cz) continue;
                StringBuilder row = new StringBuilder("Witch");
                for (int i = 0; i < 3; i++) row.append(" ").append(Double.toString(pos.d(i)));
                row.append(" ").append(tag.f("Health"));
                row.append(" ").append(tag.d("PersistenceRequired"));
                witches.add(row.toString());
                if (System.getenv("FERRITE_DEBUG_WITCH") != null) {
                    System.out.println(tag);
                }
            }
            java.util.Collections.sort(witches);
            Files.write(java.nio.file.Paths.get(outPath + ".witches"), witches, java.nio.charset.StandardCharsets.UTF_8);
        }
        if (System.getenv("FERRITE_DEBUG_STRUCTURE") != null) {
            debugStructures(world);
        }
        if (mode.equals("village") || mode.equals("pyramid") || mode.equals("jungle") || mode.equals("isolated") || mode.equals("stronghold")) {
            java.util.List<String> chests = new java.util.ArrayList<>();
            for (int x = cx * 16; x < (cx + countX) * 16; x++) {
                for (int z = cz * 16; z < (cz + countZ) * 16; z++) {
                    for (int y = 0; y < 256; y++) {
                        int id = aji.b(world.a(x, y, z));
                        if (id != 54 && id != 23) continue;
                        dh tag = new dh();
                        world.o(x, y, z).b(tag);
                        StringBuilder row = new StringBuilder(x + " " + y + " " + z);
                        appendItems(row, tag);
                        chests.add(row.toString());
                    }
                }
            }
            Files.write(java.nio.file.Paths.get(outPath + ".chests"), chests, java.nio.charset.StandardCharsets.UTF_8);
        }
        int written = 0;
        int populated = 0;
        DataOutputStream out = new DataOutputStream(new FileOutputStream(outPath));
        header(out, mode, structures, seed, cx, cz, countX, countZ);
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
                            if((mode.equals("portal") || mode.equals("stronghold")) && id==52){dh tag=new dh();world.o(wx,y,wz).b(tag);Files.write(java.nio.file.Paths.get(outPath+".mob"), java.util.Collections.singletonList(wx+" "+y+" "+wz+" "+tag.j("EntityId")),StandardCharsets.UTF_8);}
                            out.writeShort(id);
                            out.writeByte(world.e(wx, y, wz));
                        }
                    }
                }
                byte[] biomes = chunk.m();
                out.write(biomes, 0, 256);
                for (int lz = 0; lz < 16; lz++) {
                    for (int lx = 0; lx < 16; lx++) {
                        out.writeInt(chunk.b(lx, lz)); // Chunk.getHeightValue, not a block scan
                    }
                }
                written++;
            }
        }
        out.close();
        System.out.println(
            "wrote " + written + " chunks, populated " + populated
                + " in " + (System.currentTimeMillis() - started) + " ms -> " + outPath);
    }

    static void appendItems(StringBuilder row, dh tag) {
        dq items = tag.c("Items", 10);
        for (int i = 0; i < items.c(); i++) {
            dh item = items.b(i);
            row.append(" ").append(item.f("Slot")).append(":").append(item.f("id"))
               .append(":").append(item.f("Count")).append(":").append(item.f("Damage"));
            dq enchants = item.m("tag").c("StoredEnchantments", 10);
            for (int j = 0; j < enchants.c(); j++)
                row.append("+").append(enchants.b(j).f("id")).append(":").append(enchants.b(j).f("lvl"));
        }
    }

    // Control the placement and world streams separately. Compare the public
    // world-generation spawner, not the later tick-based mob spawner.
    static void animalCases() throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        Path dir = Files.createTempDirectory("ferrite-animals-");
        Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "animals", false),
                new ahj(12345L, ahk.b, false, false, ahm.b));
        world.y = true;
        world.store.loadOnProvide = false;
        for (int x = 0; x <= 1; x++) for (int z = 0; z <= 1; z++) world.store.raw(x, z);
        for (int x = 8; x < 24; x++) for (int z = 8; z < 24; z++)
            world.d(x, 159, z, aji.e(2), 0, 2);
        // Probe the placement predicate independently of the height lookup.
        for (int id : new int[]{0, 1, 2, 7, 8, 9, 10, 11, 12, 17, 18, 20, 31, 32, 37, 39,
                44, 53, 60, 78, 79, 80, 81, 85, 86, 89, 95, 99, 100, 103, 106, 110, 111,
                126, 154, 161, 162, 163, 174}) {
            if (aji.e(id) == null) continue;
            for (int meta : new int[]{0, 4, 7, 8}) {
                StringBuilder allowed = new StringBuilder();
                for (int layer = 0; layer < 3; layer++) {
                    world.d(4, 161, 4, aji.e(0), 0, 2);
                    world.d(4, 160, 4, aji.e(0), 0, 2);
                    world.d(4, 159, 4, aji.e(2), 0, 2);
                    world.d(4, 159 + layer, 4, aji.e(id), meta, 2);
                    if (aji.b(world.a(4, 159 + layer, 4)) != id) allowed.append('-');
                    else allowed.append(aho.a(sx.b, world, 4, 160, 4) ? '1' : '0');
                }
                System.out.println("surface " + id + " " + meta + " " + allowed);
            }
        }
        // Registry slot 161 aliases the biome object with internal ID 160.
        for (int slot = 0; slot < ahu.n().length; slot++) {
            ahu biome = ahu.n()[slot];
            if (biome == null || slot == 8 || slot == 9) continue;
            StringBuilder list = new StringBuilder("biome ").append(slot);
            for (Object value : biome.a(sx.b)) {
                ahx entry = (ahx)value;
                String name = null;
                for (int id = 1; id < 256; id++) if (sg.a(id) == entry.b) name = sg.b(id);
                if (name == null) throw new IllegalStateException(entry.toString());
                list.append(' ').append(name).append(':').append(entry.a).append(':')
                    .append(entry.c).append(':').append(entry.d);
            }
            System.out.println(list);
            animalRun(world, biome, slot, 12345L);
            // Pick a world seed for each possible weighted outcome in these
            // lists, including low-frequency wolves and horses.
            if (slot == 1 || slot == 5) {
                int total = 0;
                for (Object value : biome.a(sx.b)) total += ((ahx)value).a;
                int first = 0;
                for (Object value : biome.a(sx.b)) {
                    long seed = 0;
                    while (new java.util.Random(seed ^ 0x616e696d616cL).nextInt(total) != first) seed++;
                    animalRun(world, biome, slot, seed);
                    first += ((ahx)value).a;
                }
            }
        }
    }

    static void animalRun(Oracle1710 world, ahu biome, int slot, long seed) {
        int start = world.e.size();
        world.s.setSeed(seed ^ 0x616e696d616cL);
        java.util.Random placement = new java.util.Random(4096);
        aho.a(world, biome, 8, 8, 16, 16, placement);
        java.util.List<String> animals = new java.util.ArrayList<>();
        for (int i = start; i < world.e.size(); i++) {
            dh tag = new dh();
            if (!((sa)world.e.get(i)).d(tag)) throw new IllegalStateException("missing animal NBT");
            dq pos = tag.c("Pos", 6);
            animals.add(tag.j("id") + ":" + pos.d(0) + ":" + pos.d(1) + ":" + pos.d(2));
        }
        java.util.Collections.sort(animals);
        System.out.println("spawn " + slot + " " + seed + " " + placement.nextLong()
                + (animals.isEmpty() ? "" : " " + String.join(" ", animals)));
    }

    // Place a crossing in every order. Record shapes after each prefix too,
    // so corners, straight runs and T junctions have independent assertions.
    static void railCases() throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        Path dir = Files.createTempDirectory("ferrite-rails-");
        Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "rails", false),
                new ahj(1L, ahk.b, false, false, ahm.b));
        world.y = true;
        world.store.loadOnProvide = false;
        world.store.raw(0, 0);
        railOrders(world, "");
    }

    static void railOrders(Oracle1710 world, String order) {
        if (order.length() < 5) {
            for (char c = '0'; c <= '4'; c++)
                if (order.indexOf(c) < 0) railOrders(world, order + c);
            return;
        }
        // centre, north, south, west, east. 0 = level, otherwise one raised arm.
        int[] x = {8, 8, 8, 7, 9}, z = {8, 7, 9, 8, 8};
        for (int raised = 0; raised <= 4; raised++) {
            int[] y = {160, 160, 160, 160, 160};
            if (raised != 0) y[raised]++;
            for (int i = 0; i < 5; i++) {
                world.d(x[i], 161, z[i], aji.e(0), 0, 2);
                world.d(x[i], 160, z[i], aji.e(0), 0, 2);
                world.d(x[i], y[i] - 1, z[i], aji.e(1), 0, 2);
            }
            StringBuilder row = new StringBuilder(order).append(' ').append(raised);
            for (int step = 0; step < 5; step++) {
                int i = order.charAt(step) - '0';
                world.d(x[i], y[i], z[i], aji.e(66), i >= 3 ? 1 : 0, 2);
                row.append(' ');
                for (int j = 0; j < 5; j++)
                    row.append(aji.b(world.a(x[j], y[j], z[j])) == 66
                            ? (char) ('0' + world.e(x[j], y[j], z[j])) : '-');
            }
            System.out.println(row);
        }
    }

    // A stone box with one doorway works for either width of WorldGenDungeons.
    static void dungeons() throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        Path dir = Files.createTempDirectory("ferrite-dungeons-");
        Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "dungeons", false),
                new ahj(1L, ahk.b, false, false, ahm.b));
        world.y = true;
        world.store.loadOnProvide = false;
        for (int seed = 0; seed < 64; seed++) {
            int x = seed * 16 + 8;
            world.store.raw(seed, 0);
            for (int dx = -4; dx <= 4; dx++)
                for (int z = 4; z <= 12; z++)
                    for (int y = 158; y <= 164; y++) {
                        boolean door = dx >= 3 && z == 8 && (y == 160 || y == 161);
                        world.d(x + dx, y, z, aji.e(door ? 0 : 1), 0, 2);
                    }
            java.util.Random rng = new java.util.Random(seed);
            if (!new asd().a(world, rng, x, 160, 8)) throw new AssertionError(seed);
            dh tag = new dh();
            world.o(x, 160, 8).b(tag);
            System.out.println("room " + seed + " " + tag.j("EntityId") + " " + rng.nextLong());
            for (int xx = x - 3; xx <= x + 3; xx++)
                for (int zz = 5; zz <= 11; zz++) {
                    if (aji.b(world.a(xx, 160, zz)) != 54) continue;
                    dh chest = new dh();
                    world.o(xx, 160, zz).b(chest);
                    dq items = chest.c("Items", 10);
                    System.out.print("chest " + xx + " " + zz);
                    for (int i = 0; i < items.c(); i++) {
                        dh item = items.b(i);
                        System.out.print(" " + item.f("Slot") + ":" + item.f("id") + ":" + item.f("Count"));
                        dq enchants = item.m("tag").c("StoredEnchantments", 10);
                        for (int j = 0; j < enchants.c(); j++)
                            System.out.print("+" + enchants.b(j).f("id") + ":" + enchants.b(j).f("lvl"));
                    }
                    System.out.println();
                }
        }
    }

    // A platform above the terrain isolates the large oak from other decorators.
    static void bigOak() throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        Path dir = Files.createTempDirectory("ferrite-tree-");
        Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "tree", false),
                new ahj(1L, ahk.b, false, false, ahm.b));
        world.y = true;
        world.store.loadOnProvide = false;
        for (int seed : new int[]{1, 2, 3, 42, 12345}) {
            int x = (seed % 1000) * 64 + 8;
            for (int dx = -1; dx <= 1; dx++)
                for (int dz = -1; dz <= 1; dz++)
                    world.store.raw((x >> 4) + dx, dz);
            world.d(x, 159, 8, aji.e(2), 0, 2);
            ard oak = new ard(false);
            oak.a(1.0, 1.0, 1.0);
            if (!oak.a(world, new java.util.Random(seed), x, 160, 8))
                throw new AssertionError("oak rejected " + seed);
            long hash = 0xcbf29ce484222325L;
            for (int xx = x - 8; xx < x + 8; xx++)
                for (int zz = 0; zz < 16; zz++)
                    for (int y = 160; y < 180; y++) {
                        int state = aji.b(world.a(xx, y, zz)) * 16 + world.e(xx, y, zz);
                        hash = (hash ^ state) * 0x100000001b3L;
                    }
            System.out.printf("%d %016x%n", seed, hash);
        }
    }

    static void debugStructures(Oracle1710 world) throws Exception {
        java.lang.reflect.Field scattered = aqz.class.getDeclaredField("x");
        java.lang.reflect.Field structures = ave.class.getDeclaredField("d");
        java.lang.reflect.Field bounds = avk.class.getDeclaredField("f");
        java.lang.reflect.Field orientation = avk.class.getDeclaredField("g");
        java.lang.reflect.Field hpos = aue.class.getDeclaredField("d");
        scattered.setAccessible(true);
        structures.setAccessible(true);
        bounds.setAccessible(true);
        orientation.setAccessible(true);
        hpos.setAccessible(true);
        for (String field : new String[] { "w", "v", "u", "x" }) {
            java.lang.reflect.Field generatorField = aqz.class.getDeclaredField(field);
            generatorField.setAccessible(true);
            Object generator = field.equals("x") ? scattered.get(world.store.generator) : generatorField.get(world.store.generator);
            Map<?, ?> starts = (Map<?, ?>) structures.get(generator);
            for (Map.Entry<?, ?> entry : starts.entrySet()) {
                avm start = (avm) entry.getValue();
                for (Object value : start.a) {
                    avk component = (avk) value;
                    asv box = (asv) bounds.get(component);
                    System.out.println(field + " " + entry.getKey() + " " + component.getClass().getName()
                            + " orientation " + orientation.get(component)
                            + (component instanceof aue ? " hpos " + hpos.get(component) : "")
                            + " bounds " + box.a + " " + box.b + " " + box.c + " "
                            + box.d + " " + box.e + " " + box.f);
                }
            }
        }
    }

    // Compare the generator predicates, including rejected chunks. A positive
    // predicate alone does not guarantee a completed village or its pieces.
    static void starts(String[] args) throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        int radius = Integer.parseInt(args[1]);
        try (java.io.BufferedWriter out = Files.newBufferedWriter(
                java.nio.file.Paths.get(args[2]), StandardCharsets.UTF_8)) {
            for (int i = 3; i < args.length; i++) {
                long seed = Long.parseLong(args[i]);
                Path dir = Files.createTempDirectory("ferrite-starts-");
                ahj settings = new ahj(seed, ahk.b, true, false, ahm.b);
                Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "oracle", false), settings);
                boolean strongholds = args[0].equals("strongholds");
                if (!strongholds) {
                    out.write("seed " + seed + " " + radius);
                    out.newLine();
                }
                for (ave generator : new ave[] {new asw(), new avn(), new aug(), new atx()}) {
                    boolean villages = args[0].equals("villages");
                    if (villages && !(generator instanceof avn)) continue;
                    boolean mines = args[0].equals("mines");
                    if (mines && !(generator instanceof asw)) continue;
                    if (strongholds && !(generator instanceof aug)) continue;
                    generator.c = world;
                    generator.b.setSeed(seed);
                    long mx = generator.b.nextLong();
                    long mz = generator.b.nextLong();
                    for (int x = -radius; x <= radius; x++) {
                        for (int z = -radius; z <= radius; z++) {
                            generator.b.setSeed(x * mx ^ z * mz ^ seed);
                            generator.b.nextInt();
                            if (!generator.a(x, z)) continue;
                            if (strongholds) {
                                avm layout = generator.b(x, z);
                                long next = generator.b.nextLong();
                                java.util.Random rng = new java.util.Random(x * mx ^ z * mz ^ seed);
                                rng.nextInt();
                                int attempts = 0;
                                auh start = null;
                                while (attempts < 1000) {
                                    attempts++;
                                    start = new auh(world, rng, x, z);
                                    boolean found = false;
                                    for (Object value : start.a) {
                                        avk piece = (avk) value;
                                        if (avi.a(piece).equals("SHPR")) { found = true; break; }
                                    }
                                    if (found) break;
                                }
                                if (start == null) throw new AssertionError("stronghold runaway at " + x + "," + z);
                                if (rng.nextLong() != next) throw new AssertionError("replay nextLong mismatch at " + x + "," + z);
                                out.write("S " + seed + " " + x + " " + z + " " + attempts + " " + start.a.size() + " " + next);
                                out.newLine();
                                for (Object value : start.a) {
                                    avk piece = (avk) value;
                                    asv b = piece.c();
                                    out.write("P " + avi.a(piece) + " " + piece.d() + " " + piece.g
                                            + " " + b.a + " " + b.b + " " + b.c + " " + b.d + " " + b.e + " " + b.f);
                                    out.newLine();
                                }
                                continue;
                            }
                            if (villages) {
                                avm village = generator.b(x, z);
                                out.write("village " + x + " " + z + " " + village.d() + " " + village.a.size());
                                out.newLine();
                                for (Object value : village.a) {
                                    avk piece = (avk) value;
                                    asv b = piece.c();
                                    out.write(piece.getClass().getSimpleName() + " " + piece.d() + " " + piece.g
                                            + " " + b.a + " " + b.b + " " + b.c + " " + b.d + " " + b.e + " " + b.f);
                                    dh data = new dh();
                                    piece.a(data);
                                    for (String key : new String[]{"Desert", "Terrace", "C", "T", "CA", "CB", "CC", "CD"}) {
                                        if (data.c(key)) out.write(" " + data.f(key));
                                    }
                                    out.newLine();
                                }
                                continue;
                            }
                            if (mines) {
                                avm mine = generator.b(x, z);
                                out.write("mine " + x + " " + z + " " + mine.a.size());
                                out.newLine();
                                for (Object value : mine.a) {
                                    avk piece = (avk) value;
                                    asv b = piece.c();
                                    String tag = piece instanceof ata ? "room" : piece instanceof asy ?
                                            "corridor" : piece instanceof asz ? "crossing" : "stairs";
                                    out.write(tag + " " + piece.d() + " " + b.a + " " + b.b + " " + b.c
                                            + " " + b.d + " " + b.e + " " + b.f);
                                    out.newLine();
                                }
                                continue;
                            }
                            String name = generator.a();
                            if (generator instanceof atx) {
                                int biome = idOf(world.v().a(x * 16 + 8, z * 16 + 8));
                                name = biome == 6 ? "WitchHut"
                                        : (biome == 2 || biome == 17 ? "DesertTemple" : "JungleTemple");
                            }
                            out.write(name + " " + x + " " + z);
                            out.newLine();
                        }
                    }
                }
            }
        }
    }

    static void temples(String[] args) throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        long seed = Long.parseLong(args[1]);
        Path dir = Files.createTempDirectory("ferrite-oracle-");
        ahj settings = new ahj(seed, ahk.b, true, false, ahm.b);
        Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "oracle", false), settings);
        world.y = true;
        atx generator = new atx();
        java.lang.reflect.Field worldField = aqx.class.getDeclaredField("c");
        java.lang.reflect.Field randomField = aqx.class.getDeclaredField("b");
        java.lang.reflect.Method candidate = atx.class.getDeclaredMethod("a", int.class, int.class);
        java.lang.reflect.Method start = atx.class.getDeclaredMethod("b", int.class, int.class);
        worldField.setAccessible(true);
        randomField.setAccessible(true);
        candidate.setAccessible(true);
        start.setAccessible(true);
        worldField.set(generator, world);
        randomField.set(generator, new java.util.Random());
        for (int cx = Integer.parseInt(args[2]); cx <= Integer.parseInt(args[4]); cx++) {
            for (int cz = Integer.parseInt(args[3]); cz <= Integer.parseInt(args[5]); cz++) {
                randomField.set(generator, new java.util.Random());
                if ((Boolean) candidate.invoke(generator, cx, cz)) {
                    avm structure = (avm) start.invoke(generator, cx, cz);
                    System.out.println(cx + " " + cz + " " + structure.a.getFirst().getClass().getName());
                }
            }
        }
    }

    static void biomeSamples(String[] args) throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        long seed = Long.parseLong(args[1]);
        int radius = Integer.parseInt(args[2]);
        Path dir = Files.createTempDirectory("ferrite-oracle-");
        ahj settings = new ahj(seed, ahk.b, true, false, ahm.b);
        Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "oracle", false), settings);
        world.y = true;
        java.util.TreeMap<Integer, int[]> closest = new java.util.TreeMap<>();
        for (int x = -radius; x <= radius; x += 2) {
            for (int z = -radius; z <= radius; z += 2) {
                int biome = idOf(world.v().a(x * 16 + 8, z * 16 + 8));
                int dist = x * x + z * z;
                int[] cur = closest.get(biome);
                if (cur == null || dist < cur[0]) {
                    closest.put(biome, new int[]{dist, x, z});
                }
            }
        }
        for (Map.Entry<Integer, int[]> e : closest.entrySet()) {
            int[] v = e.getValue();
            System.out.println("sample " + e.getKey() + " " + v[1] + " " + v[2]);
        }
    }
    static void locate(String[] args) throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        long seed = Long.parseLong(args[1]);
        Path dir = Files.createTempDirectory("ferrite-oracle-");
        ahj settings = new ahj(seed, ahk.b, true, false, ahm.b);
        Oracle1710 world = new Oracle1710(new ayq(dir.toFile(), "oracle", false), settings);
        world.y = true;
        int x = Integer.parseInt(args[3]);
        int z = Integer.parseInt(args[4]);
        agt position = world.store.generator.a(world, args[2], x, 64, z);
        if (position == null) {
            System.out.println(args[2] + " not found");
        } else {
            System.out.println(args[2] + " at " + position.a + " " + position.b + " " + position.c
                    + " chunk " + (position.a >> 4) + " " + (position.c >> 4));
        }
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
    static final int RECORD_BYTES = 9 + 65536 * 3 + 256 + 256 * Integer.BYTES;
    static final String JAR_SHA1 = "952438ac4e01b4d115c5fc38f891710c4941df29";

    static void header(DataOutputStream out, String mode, boolean structures, long seed,
            int cx, int cz, int countX, int countZ) throws Exception {
        out.write("FWORACLE".getBytes(StandardCharsets.US_ASCII));
        out.writeShort(2);
        out.writeByte(mode.equals("raw") ? 0 : mode.equals("mine") ? 2 : mode.equals("pyramid") ? 3 : mode.equals("jungle") ? 4 : mode.equals("village") ? 5 : mode.equals("portal") ? 6 : mode.equals("passages") ? 7 : mode.equals("stairs") ? 8 : mode.equals("stronghold") ? 9 : 1);
        out.writeByte(structures ? 1 : 0);
        out.writeLong(seed);
        out.writeInt(cx);
        out.writeInt(cz);
        out.writeInt(countX);
        out.writeInt(countZ);
        out.writeInt(Math.multiplyExact(countX, countZ));
        out.writeInt(RECORD_BYTES);
        for (String value : new String[] { "default", "1.7.10", JAR_SHA1 }) {
            byte[] bytes = value.getBytes(StandardCharsets.UTF_8);
            out.writeByte(bytes.length);
            out.write(bytes);
        }
    }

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

        apx raw(int x, int z) {
            long key = key(x, z);
            apx chunk = this.chunks.get(key);
            if (chunk == null) {
                chunk = this.generator.d(x, z);
                this.chunks.put(key, chunk);
                chunk.c();
            }
            return chunk;
        }

        void populate(int x, int z) {
            apx chunk = this.raw(x, z);
            if (!chunk.k) {
                chunk.p();
                this.generator.a(this, x, z);
                chunk.e();
            }
        }

        /** ChunkProviderServer.loadChunk: generate, remember, then populateChunk. */
        apx load(int x, int z) {
            apx chunk = this.raw(x, z);
            chunk.a(this, this, x, z);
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
