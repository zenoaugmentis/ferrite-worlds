// Builds a vanilla 1.7.10 overworld without the dedicated server loop.
// javac --release 8 -cp minecraft_server.1.7.10.jar -d out tools/ProbeWorld1710.java
// java -cp out;jar ProbeWorld1710 <dir>

import java.io.File;
import java.net.Proxy;

public class ProbeWorld1710 extends net.minecraft.server.MinecraftServer {
    ProbeWorld1710(File dir) {
        super(dir, Proxy.NO_PROXY);
    }

    protected boolean e() { return false; }
    public boolean h() { return true; }
    public ahk i() { return ahk.b; }
    public rd j() { return rd.b; }
    public boolean k() { return false; }
    public int l() { return 0; }
    public boolean m() { return false; }
    public boolean X() { return false; }
    public boolean ad() { return true; }
    public String a(ahk mode, boolean structures) { return "probe"; }
    public int ao() { return 256; }

    public static void main(String[] args) {
        try {
            run(args);
        } catch (Throwable error) {
            error.printStackTrace(System.out);
            System.exit(1);
        }
    }

    static void run(String[] args) throws Exception {
        Class.forName("kl").getMethod("b").invoke(null);
        for (ahk mode : ahk.values()) {
            System.out.println("mode " + mode.name() + " id " + mode.a());
        }
        for (int i = 0; i < ahm.a.length; i++) {
            if (ahm.a[i] != null) System.out.println("type " + i + " " + ahm.a[i].a());
        }
        for (rd diff : rd.values()) {
            System.out.println("diff " + diff.name());
        }
        File dir = new File(args.length > 0 ? args[0] : "probe-world");
        dir.mkdirs();
        ProbeWorld1710 server = new ProbeWorld1710(dir);
        azc save = new ayn(dir).a("probe", true);
        ahj settings = new ahj(12345L, ahk.b, true, false, ahm.b);
        mt world = new mt(server, save, "probe", 0, settings, server.b);
        System.out.println("world seed " + world.H());
        apx chunk = world.d(0, 0);
        System.out.println("chunk " + chunk);
    }
}
