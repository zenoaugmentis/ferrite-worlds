// Blocks whose material blocks movement, which is not the same as isSolid.
// javac --release 8 -cp minecraft_server.1.7.10.jar -d out tools/DumpMove1710.java
// java -cp out;minecraft_server.1.7.10.jar DumpMove1710

public class DumpMove1710 {
    public static void main(String[] args) throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        for (int id = 0; id < 256; id++) {
            aji block = aji.e(id);
            if (block == null || (id != 0 && block == ajn.a) || aji.b(block) != id) {
                continue;
            }
            awt material = block.o();
            boolean solid = material.a();
            boolean liquid = material.d();
            boolean movement = material.c();
            if (movement != (solid || liquid)) {
                System.out.println(id + " move " + movement + " solid " + solid + " liquid " + liquid);
            }
        }
    }
}
