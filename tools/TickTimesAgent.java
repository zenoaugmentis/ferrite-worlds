// A Java agent for the vanilla 1.7.10 server (D11): writes the work time of
// every tick, in microseconds, one per line, to the file given as its
// argument, and every second a line "# at <ms> <tick>" for the rate.
//
// Vanilla keeps the last 100 tick times in MinecraftServer.tickTimeArray
// (`g` in the obfuscated 1.7.10 jar; the only long[] field) at index
// tickCounter % 100, written after the tick's work (`nanoTime() - start`),
// before the wait for the next tick: the same span Ferrite measures. The
// agent reads the array once a second, so no tick is overwritten before it
// is read. tickCounter is the int field that grows by about 20 a second.
//
//   javac --release 8 -d out tools/TickTimesAgent.java
//   jar cfm tick-agent.jar manifest.txt -C out .   (Premain-Class: TickTimesAgent)
//   java -javaagent:tick-agent.jar=ticks.txt -jar minecraft_server.1.7.10.jar nogui
import java.io.FileWriter;
import java.io.PrintWriter;
import java.lang.instrument.Instrumentation;
import java.lang.reflect.Field;
import java.lang.reflect.Modifier;
import java.util.ArrayList;
import java.util.List;

public class TickTimesAgent {
    public static void premain(String args, Instrumentation instrumentation) {
        Thread thread = new Thread(() -> {
            try {
                run(args);
            } catch (Throwable error) {
                System.err.println("TickTimesAgent: " + error);
            }
        }, "tick-times-agent");
        thread.setDaemon(true);
        thread.start();
    }

    private static void run(String out) throws Exception {
        Class<?> serverClass = null;
        while (serverClass == null) {
            try {
                serverClass = Class.forName("net.minecraft.server.MinecraftServer");
            } catch (ClassNotFoundException notYet) {
                Thread.sleep(200);
            }
        }
        Field instanceField = null;
        Field timesField = null;
        List<Field> ints = new ArrayList<>();
        for (Field field : serverClass.getDeclaredFields()) {
            field.setAccessible(true);
            boolean isStatic = Modifier.isStatic(field.getModifiers());
            if (isStatic && field.getType() == serverClass) {
                instanceField = field;
            } else if (!isStatic && field.getType() == long[].class) {
                timesField = field;
            } else if (!isStatic && field.getType() == int.class) {
                ints.add(field);
            }
        }
        Object server = null;
        while (server == null) {
            server = instanceField.get(null);
            Thread.sleep(200);
        }
        // The tick counter: the int that grows by about 20 in a second.
        Field counter = null;
        while (counter == null) {
            int[] before = new int[ints.size()];
            for (int i = 0; i < before.length; i++) before[i] = ints.get(i).getInt(server);
            Thread.sleep(1000);
            for (int i = 0; i < before.length; i++) {
                int grown = ints.get(i).getInt(server) - before[i];
                if (grown >= 10 && grown <= 30) {
                    counter = ints.get(i);
                    break;
                }
            }
        }
        System.out.println("TickTimesAgent: counting ticks with field " + counter.getName());
        long[] times = (long[]) timesField.get(server);
        try (PrintWriter writer = new PrintWriter(new FileWriter(out, false))) {
            // The tick in progress has its counter but not its time yet.
            int done = counter.getInt(server) - 1;
            while (true) {
                Thread.sleep(1000);
                int now = counter.getInt(server) - 1;
                if (now - done > 99) {
                    writer.println("# lost " + (now - done - 99) + " ticks");
                    done = now - 99;
                }
                for (int tick = done + 1; tick <= now; tick++) {
                    writer.println(times[tick % 100] / 1000);
                }
                // Wall time and tick count, for the tick rate.
                writer.println("# at " + System.currentTimeMillis() + " " + now);
                writer.flush();
                done = now;
            }
        }
    }
}
