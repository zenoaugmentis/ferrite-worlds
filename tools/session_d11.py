"""D11: the first session, scripted, with its timings.

``run`` plays one session on a copy of a world, on Ferrite or on the vanilla
1.7.10 server, with four bots as the load:

1. The bots join one by one and are put on fixed start points by ``tp``,
   through a point 32 blocks away, so that every walk starts with the view
   centred on its start point whatever the join (`hop_for`).
2. One bot breaks a grass block by hand; the others watch for the change.
3. The bots walk ~95 blocks east, west, north and south at walking speed.
   With ``--chunk-delay`` (Ferrite only), a column on the east route is
   delayed (``--debug-chunk-delay``), so the east bot is held at the edge
   until it comes. Without it, the load is the same on both servers and no
   bot may be corrected.
4. ``save-all``, the bots leave, the server stops.
5. The server starts again on the same files; the bots join again. Each must
   come back where it stopped, and the broken block must come as air in the
   chunk data.

``RESULT: ok`` needs the whole session: every view complete (each column of
the view square around the player, as vanilla sends it), every column the
server must send on each walk arrived, every bot at the end of its route, no
error in a walking thread, the dig seen by all, and on Ferrite the east bot
inside the delayed column only once it came. Ferrite sends only chunks with
``TerrainPopulated`` and ``LightPopulated`` (vanilla populates and lights the
others first; Ferrite cannot before world generation, D12), so for Ferrite
those are left out of the expected views; their count is in the result. On
the walk none may be left out, so that both servers send the same columns:
``prepare`` makes such a world, vanilla lighting every chunk on the routes.

What the clients see is measured the same way on both servers: time to the
first position and to a full view, chunk lag on the walk (from the column
coming into view distance of the bot to its arrival), the block change
latency, corrections. The servers' own figures: Ferrite writes its tick
time, chunk read and wait times and queue sizes (``--metrics``); vanilla's
tick times come from its ``tickTimeArray`` through ``TickTimesAgent``.

``prepare`` copies a world after vanilla lit the routes; ``report`` puts
several results into one Markdown table.

Only the standard library is used.
"""
import argparse
import json
import platform
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import anvil_1710 as anvil  # noqa: E402
import trace_d09 as d09  # noqa: E402

VIEW = 4
STEP = 0.2158          # blocks per tick when walking (vanilla, on the ground)
TICK = 0.05
RECENTRE = 8.0         # blocks before vanilla moves the view (and a new chunk)
HOP = 32.0             # blocks: the tp before the start point (`hop_for`)
ENTER_SLACK = 0.25     # s: a move accepted as the delayed column is still in flight
REJECTED = 0.25        # s: a move answered by a correction this soon was not kept
DELAYED = (34, -34)    # on the east route; Ferrite only
DELAY_MS = 20000
DIG = (463, 3, -542)   # grass next to the start points
BOTS = [
    # name, start, end
    ("D11Bot1", (462.5, 4.0, -540.5), (558.5, 4.0, -540.5)),  # east
    ("D11Bot2", (459.5, 4.0, -540.5), (363.5, 4.0, -540.5)),  # west
    ("D11Bot3", (461.5, 4.0, -543.5), (461.5, 4.0, -639.5)),  # north
    ("D11Bot4", (461.5, 4.0, -538.5), (461.5, 4.0, -444.5)),  # south
]
WATCH = (0x21, 0x22, 0x23, 0x26)
C2S_DIG = 0x07
# Log lines that mean something went wrong.
FLAGS = ("failed:", "Saving failed", "moved wrongly", "moved too quickly",
         "Can't keep up", "ferrite-server:", "Kicking")
# Vanilla on a fresh server directory: its lists do not exist yet.
BENIGN = ("FileNotFoundException: banned-players.json", "FileNotFoundException: banned-ips.json",
          "FileNotFoundException: ops.json", "FileNotFoundException: whitelist.json",
          # log4j racing the shutdown hook when vanilla stops.
          "AppenderLoggingException", "java.io.IOException: Stream Closed")

VANILLA_PROPERTIES = d09.S09_PROPERTIES.replace(
    "view-distance=3", f"view-distance={VIEW}").replace(
    "motd=Ferrite D09 S09 reference", "motd=Ferrite D11 reference")


def percentiles(values):
    """Nearest-rank p50/p95/p99 and max, as Ferrite reports them."""
    values = sorted(values)
    if not values:
        return {"count": 0, "p50": 0, "p95": 0, "p99": 0, "max": 0}

    def rank(p):
        k = -(-p * len(values) // 100)  # ceil
        return values[min(len(values), max(1, k)) - 1]
    return {"count": len(values), "p50": rank(50), "p95": rank(95), "p99": rank(99),
            "max": values[-1]}


def chunk_of(x, z):
    """Vanilla's chunk of a position: ``(int) pos >> 4``, cut toward zero."""
    return int(x) >> 4, int(z) >> 4


def view_of(centre):
    cx, cz = centre
    return {(cx + i, cz + j) for i in range(-VIEW, VIEW + 1) for j in range(-VIEW, VIEW + 1)}


def expected_view(at, sendable=None):
    """The columns of the view around a position, (x, y, z) or (x, z); with
    ``sendable``, only those."""
    view = view_of(chunk_of(at[0], at[-1]))
    return view if sendable is None else view & sendable


def populated(world):
    """Columns of a world populated and lit: what Ferrite sends."""
    out = set()
    for path in (Path(world) / "region").glob("r.*.*.mca"):
        rx, rz = (int(part) for part in path.name.split(".")[1:3])
        for index, blob in anvil.read_region(path.read_bytes()).items():
            _, root = anvil.nbt_decode(blob.nbt)
            level = root["Level"]
            if all(level.get(name) is not None and level.get(name).value
                   for name in ("TerrainPopulated", "LightPopulated")):
                out.add((rx * 32 + index % 32, rz * 32 + index // 32))
    return out


def moved_view(managed, at):
    """Where the server keeps the view after a move or a teleport to `at`
    from `managed` (x, z): vanilla moves it only after 8 blocks into another
    chunk."""
    dx, dz = at[0] - managed[0], at[-1] - managed[1]
    if dx * dx + dz * dz >= RECENTRE * RECENTRE and chunk_of(at[0], at[-1]) != chunk_of(*managed):
        return at[0], at[-1]
    return managed


def required_columns(path, start, managed, sendable=None):
    """{column: time} the server must send on a walk, by vanilla's rule
    (``PlayerManager.updatePlayerPertinentChunks``): the view moves once the
    player is 8 blocks from where it last moved and in another chunk. The
    view at ``managed`` (x, z), where the walk starts, is already there."""
    have = view_of(chunk_of(*managed))
    out = {}
    for t, x, z in path:
        if t <= start:
            continue
        if moved_view(managed, (x, z)) != managed:
            managed = (x, z)
            for column in view_of(chunk_of(x, z)) - have:
                out.setdefault(column, t)
            have |= view_of(chunk_of(x, z))
    if sendable is not None:
        out = {c: t for c, t in out.items() if c in sendable}
    return out


def columns_of(packet_id, payload):
    """(loaded, unloaded) columns in a chunk packet."""
    if packet_id == 0x26:
        count, length = struct.unpack(">hi", payload[:6])
        meta = payload[7 + length:]
        return [struct.unpack(">ii", meta[12 * i:12 * i + 8]) for i in range(count)], []
    if packet_id == 0x21:
        x, z, ground_up, primary = struct.unpack(">ii?H", payload[:11])
        if ground_up and primary == 0:
            return [], [(x, z)]
        return [(x, z)], []
    return [], []


def block_changes(packet_id, payload):
    """[((x, y, z), id)] in a Block Change or Multi Block Change."""
    if packet_id == 0x23:
        x, y, z = struct.unpack(">iBi", payload[:9])
        value, _ = d09.read_varint(payload, 9)
        return [((x, y, z), value)]
    if packet_id == 0x22:
        cx, cz, count = struct.unpack(">iih", payload[:10])
        out = []
        for i in range(count):
            (record,) = struct.unpack(">I", payload[14 + 4 * i:18 + 4 * i])
            local = record >> 16
            out.append(((cx * 16 + (local >> 12), local & 0xff, cz * 16 + (local >> 8 & 15)),
                        record >> 4 & 0xfff))
        return out
    return []


def block_in_chunks(packet_id, payload, at):
    """(id, meta) of one block if a chunk packet carries its column."""
    if packet_id == 0x21:
        x, z, ground_up, primary, add, length = struct.unpack(">ii?HHi", payload[:17])
        if not ground_up or primary == 0:
            return None
        # One column: the same layout as a bulk of one.
        payload = (struct.pack(">hi?", 1, length, True) + payload[17:17 + length]
                   + struct.pack(">iiHH", x, z, primary, add))
    elif packet_id != 0x26:
        return None
    count, length = struct.unpack(">hi", payload[:6])
    meta = payload[7 + length:]
    data = None
    offset = 0
    for i in range(count):
        cx, cz, primary, add = struct.unpack(">iiHH", meta[12 * i:12 * i + 12])
        sections = [y for y in range(16) if primary >> y & 1]
        n = len(sections)
        if (cx, cz) == (at[0] >> 4, at[2] >> 4) and at[1] >> 4 in sections:
            data = data or zlib.decompress(payload[7:7 + length])
            k = sections.index(at[1] >> 4)
            j = (at[1] & 15) * 256 + (at[2] & 15) * 16 + (at[0] & 15)
            metas = offset + 4096 * n + 2048 * k
            return data[offset + 4096 * k + j], data[metas + j // 2] >> 4 * (j % 2) & 15
        offset += n * (4096 + 3 * 2048) + bin(add).count("1") * 2048 + 256
    return None


class Bot(d09.Client):
    """A client that walks and keeps what it sent and received."""

    def __init__(self, port, name):
        super().__init__(port, name, watch=WATCH)
        self.name = name
        self.connected_at = time.monotonic()
        self.path = []      # (monotonic time, x, z) of every position sent
        self.at = None

    def now(self):
        return time.monotonic() - self.started

    def wait_spawn(self, timeout=20, quiet=0.5):
        """The join position. Vanilla sends it twice; the last one counts."""
        self.wait_teleport(1, timeout=timeout)
        while self.now() - self.teleports[-1][0] < quiet:
            time.sleep(0.05)
        at = self.teleports[-1][1]
        self.echo(at, on_ground=True)
        self.at = at
        # The server adds the player to its view at the first position; a
        # second one is a move like any other.
        first = self.teleports[0][1]
        self.managed = (first[0], first[2])
        for _, later in self.teleports[1:]:
            self.managed = moved_view(self.managed, later)
        return at, self.teleports[0][0]

    def follow_tp(self, mark, target, timeout=10):
        """Confirms the teleport to `target` that came after `mark`."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for _, at in self.teleports[mark:]:
                if abs(at[0] - target[0]) < 1e-9 and abs(at[2] - target[2]) < 1e-9:
                    self.echo(at, on_ground=True)
                    self.at = at
                    self.path.append((self.now(), at[0], at[2]))
                    return at
            time.sleep(0.01)
        raise TimeoutError(f"{self.name} was not moved to {target}")

    def follow_teleport(self, count, timeout=10):
        at = self.wait_teleport(count, timeout=timeout)
        self.echo(at, on_ground=True)
        self.at = at
        self.path.append((self.now(), at[0], at[2]))
        return at

    def move(self, at):
        x, y, z = at
        self.send(d09.frame(d09.C2S_POSITION, struct.pack(">dddd?", x, y, y + 1.62, z, True)))
        self.at = at
        self.path.append((self.now(), x, z))

    def dig(self, status, at, face=1):
        x, y, z = at
        self.send(d09.frame(C2S_DIG, struct.pack(">biBib", status, x, y, z, face)))

    def columns(self):
        """{column: first arrival} and the unloads, in this bot's time."""
        arrived, unloads = {}, []
        for t, packet_id, payload in list(self.frames):
            loaded, unloaded = columns_of(packet_id, payload)
            for column in loaded:
                arrived.setdefault(column, t)
            unloads += unloaded
        return arrived, unloads

    def changes(self):
        out = []
        for t, packet_id, payload in list(self.frames):
            out += [(t, at, value) for at, value in block_changes(packet_id, payload)]
        return out

    def loaded(self):
        """{column: time it was last loaded} of the columns the client has now."""
        have = {}
        for t, packet_id, payload in list(self.frames):
            loaded, unloaded = columns_of(packet_id, payload)
            for column in unloaded:
                have.pop(column, None)
            for column in loaded:
                have[column] = t
        return have

    def wait_view(self, expected, timeout=30):
        """Waits until the client has every expected column; the last arrival
        among them."""
        deadline = time.monotonic() + timeout
        while True:
            have = self.loaded()
            missing = expected - have.keys()
            if not missing:
                return max((have[c] for c in expected), default=0.0)
            if time.monotonic() > deadline:
                raise TimeoutError(f"{self.name}: {len(missing)} of {len(expected)} view "
                                   f"columns did not come: {sorted(missing)[:10]}")
            time.sleep(0.05)

    def walk(self, end, timeout=120):
        """Walks to `end` on a straight line; corrections are followed."""
        seen = len(self.teleports)
        held = []
        next_tick = time.monotonic()
        deadline = next_tick + timeout
        while True:
            if time.monotonic() > deadline:
                raise TimeoutError(f"{self.name} did not reach {end}")
            if len(self.teleports) > seen:
                seen = len(self.teleports)
                held.append(self.teleports[-1][0])
                self.follow_teleport(seen)
            else:
                x, y, z = self.at
                dx, dz = end[0] - x, end[2] - z
                distance = (dx * dx + dz * dz) ** 0.5
                if distance < 1e-9:
                    return held
                step = min(STEP, distance)
                self.move((x + dx / distance * step, y, z + dz / distance * step))
            next_tick += TICK
            time.sleep(max(0.0, next_tick - time.monotonic()))


def same_place(a, b):
    return abs(a[0] - b[0]) < 1e-9 and abs(a[1] - b[1]) < 1e-9


def kept_path(bot, start):
    """The positions after `start` (bot time) the server kept: `bot.path`
    without the moves a correction undid.

    A correction puts the player back where the server last kept it, and
    the server ignores moves until the client confirms it (the bot echoes
    the correction at once, and that echo is in the path). So the moves
    from the last one at the correction's place up to the echo were not
    kept: the one that was answered and those already in flight. When the
    correction's place is not a position the bot sent, the moves sent less
    than ``REJECTED`` before it are taken as undone."""
    path = bot.path
    dropped = set()
    for c, at in bot.teleports:
        if c <= start:
            continue
        target = (at[0], at[-1])
        echo = next((i for i, (t, x, z) in enumerate(path)
                     if t >= c and same_place((x, z), target)), None)
        anchor = None
        if echo is not None:
            anchor = next((i for i in range(echo - 1, -1, -1)
                           if same_place(path[i][1:], target)), None)
        if anchor is None:
            dropped |= {i for i, (t, _, _) in enumerate(path) if t < c <= t + REJECTED}
        else:
            dropped |= set(range(anchor + 1, echo))
    return [p for i, p in enumerate(path) if p[0] > start and i not in dropped]


def chunk_lag(bot, start, managed, sendable=None, skip=()):
    """The columns of a walk that began at `start` (bot time) from `managed`
    (x, z), all from one history of positions, those the server kept
    (`kept_path`):

    - ``required``: the columns the server must send (`required_columns`);
      ``excluded``: those left out as not ``sendable``;
    - ``missing``: required columns that did not come after `start`;
    - ``lags`` {column: ms}: from the first kept position that brought the
      column into view distance of the bot to its first arrival after
      `start`. Moves held at the edge of a delayed column do not count.
      Columns in `skip` (the delayed one) must come, but have no lag;
    - ``early``: columns that came before any kept position brought them in
      reach. The history and the server disagree then, and the lag is not
      counted; the session check fails.

    Every required column is in reach by its own kept position, so a lag
    exists for each required column that came."""
    path = kept_path(bot, start)
    everything = required_columns(path, start, managed)
    required = (everything if sendable is None
                else {c: t for c, t in everything.items() if c in sendable})
    arrived = {}
    for t, packet_id, payload in list(bot.frames):
        if t > start:
            for column in columns_of(packet_id, payload)[0]:
                arrived.setdefault(column, t)
    in_reach = {}
    for t, x, z in path:
        for column in view_of(chunk_of(x, z)):
            in_reach.setdefault(column, t)
    lags, early = {}, []
    for c in sorted(required):
        if c not in arrived or c in skip:
            continue
        lag = round((arrived[c] - in_reach[c]) * 1000)
        if lag < 0:
            early.append(c)
        else:
            lags[c] = lag
    return {"lags": lags, "required": len(required), "excluded": len(everything) - len(required),
            "missing": sorted(c for c in required if c not in arrived), "early": early}


class Vanilla:
    def __init__(self, stand, server_dir, world, ticks_file, agent):
        self.log = []
        self.proc = subprocess.Popen(
            [str(stand / "java8/bin/java.exe"), "-Xmx1G", "-Dfile.encoding=UTF-8",
             "-Dlog4j.configurationFile=log4j2_17-111.xml",
             f"-javaagent:{agent}={ticks_file}",
             "-jar", "minecraft_server.1.7.10.jar", "nogui"],
            cwd=server_dir, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace")
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self):
        for line in self.proc.stdout:
            self.log.append(line.rstrip())

    def command(self, line):
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()

    def stop(self):
        self.command("stop")
        self.proc.wait(120)


def wait_log(server, needle, start=0, timeout=60):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        for line in server.log[start:]:
            if needle in line:
                return line
        time.sleep(0.05)
    raise TimeoutError(f"server did not log {needle!r}")


class Session:
    """One server kind on one world directory, started as often as needed."""

    def __init__(self, args, world):
        self.args = args
        self.world = world
        self.kind = args.server
        self.runs = 0
        # Ferrite sends only populated, lit chunks; vanilla does the rest.
        self.sendable = populated(world) if self.kind == "ferrite" else None
        if self.kind == "vanilla":
            self.dir = world.parent
            for name in ("minecraft_server.1.7.10.jar", "log4j2_17-111.xml", "eula.txt"):
                shutil.copy2(args.stand / "server-s06" / name, self.dir / name)
            port = d09_free_port()
            (self.dir / "server.properties").write_text(
                VANILLA_PROPERTIES.format(port=port, level=world.name), encoding="ascii")
            self.port = port

    def start(self):
        self.runs += 1
        self.started = time.monotonic()
        if self.kind == "ferrite":
            self.metrics_file = self.world.parent / f"metrics-{self.runs}.json"
            extra = ["--view-distance", str(VIEW), "--gamemode", "0",
                     "--io-threads", str(self.args.io_threads),
                     "--metrics", str(self.metrics_file)]
            if self.runs == 1 and getattr(self.args, "chunk_delay", False):
                # The walk of run 1 only; the east bot rejoins inside it.
                extra += ["--debug-chunk-delay", f"{DELAY_MS}@{DELAYED[0]},{DELAYED[1]}"]
            self.server = d09.Ferrite(self.args.ferrite, self.world, extra)
            self.port = self.server.port
            wait_log(self.server, "Server ready")
        else:
            self.ticks_file = self.world.parent / f"ticks-{self.runs}.txt"
            self.server = Vanilla(self.args.stand, self.dir, self.world, self.ticks_file,
                                  self.args.agent.resolve())
            wait_log(self.server, "Done (", timeout=300)
            wait_log(self.server, "TickTimesAgent: counting", timeout=30)

    def stop(self):
        self.server.stop()
        seconds = time.monotonic() - self.started
        if self.kind == "ferrite":
            figures = json.loads(self.metrics_file.read_text(encoding="utf-8"))
        else:
            lines = self.ticks_file.read_text().splitlines()
            ticks = [int(line) for line in lines if line.isdigit()]
            marks = [tuple(map(int, line.split()[2:4])) for line in lines if line.startswith("# at ")]
            (t0, n0), (t1, n1) = marks[0], marks[-1]
            figures = {"ticks": len(ticks), "seconds": round(seconds, 3),
                       "tps": (n1 - n0) / ((t1 - t0) / 1000) if t1 > t0 else 0.0,
                       "tick_us": percentiles(ticks),
                       "lost": sum(int(line.split()[2]) for line in
                                   self.ticks_file.read_text().splitlines() if line.startswith("# lost"))}
        flagged = [line for line in self.server.log
                   if (any(bad in line for bad in FLAGS) or "exception" in line.lower())
                   and not any(ok in line for ok in BENIGN)]
        return figures, flagged


def d09_free_port():
    import socket
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def join_all(session):
    bots, joined = [], {}
    for name, _, _ in BOTS:
        bot = Bot(session.port, name)
        at, first = bot.wait_spawn()
        expected = expected_view(bot.managed, session.sendable)
        last = bot.wait_view(expected)
        joined[name] = {"spawn": at, "managed": bot.managed,
                        "first_position_ms": round(first * 1000),
                        "view_ms": round(last * 1000), "columns": len(expected),
                        "not_populated": len(view_of(chunk_of(*bot.managed))) - len(expected)}
        bots.append(bot)
        time.sleep(0.5)
    return bots, joined


def leave_all(session, bots):
    mark = len(session.server.log)
    for bot in bots:
        # A clean end of stream, as a client that quits.
        try:
            bot.sock.shutdown(socket.SHUT_WR)
        except OSError:
            pass
    for name, _, _ in BOTS:
        wait_log(session.server, f"{name} left the game", start=mark, timeout=30)


def hop_for(managed, start, avoid=None):
    """A point 32 blocks from `start`, the farthest such from `managed`
    (x, z): a tp there and back to `start` moves the view twice, so every
    walk starts with the view at its start point, whatever the join. With
    `avoid` (a column), only points whose view does not hold it."""
    candidates = [(start[0] + dx, start[1], start[2] + dz)
                  for dx, dz in ((HOP, 0), (-HOP, 0), (0, HOP), (0, -HOP))]
    if avoid is not None:
        candidates = [c for c in candidates if avoid not in view_of(chunk_of(c[0], c[2]))]
    return max(candidates, key=lambda c: (c[0] - managed[0]) ** 2 + (c[2] - managed[1]) ** 2)


def to_starts(session, bots, joined, avoid=None):
    """Puts every bot on its start point through `hop_for`. Returns the view
    centres (= the start points) and, per bot, the columns the tp back to
    the start added and the time from that tp to the last of them."""
    walk_from, views = {}, {}
    for bot, (name, start, _) in zip(bots, BOTS):
        # The delayed column must come on the walk only.
        hop = hop_for(joined[name]["managed"], start, avoid)
        if moved_view(joined[name]["managed"], hop) != (hop[0], hop[2]):
            raise RuntimeError(f"{name}: the hop {hop} does not move the view")
        mark = len(bot.teleports)
        session.server.command("tp {} {} {} {}".format(name, *hop))
        bot.follow_tp(mark, hop)
        bot.wait_view(expected_view(hop, session.sendable))
        mark = len(bot.teleports)
        sent = bot.now()
        session.server.command("tp {} {} {} {}".format(name, *start))
        bot.follow_tp(mark, start)
        walk_from[name] = moved_view((hop[0], hop[2]), start)
        assert walk_from[name] == (start[0], start[2])
        expected = expected_view(start, session.sendable)
        bot.wait_view(expected)
        have = bot.loaded()
        new = [have[c] for c in expected if have[c] > sent]
        views[name] = {"new_columns": len(new),
                       "after_tp_ms": round((max(new) - sent) * 1000) if new else 0}
    return walk_from, views


def walk_all(bots):
    """Every bot walks its route at once. ({name: walk}, {name: error})."""
    walks, walk_errors, threads = {}, {}, []

    def walk(bot, end):
        began = time.monotonic()
        try:
            held = bot.walk(end)
        except Exception as error:  # reported in the result, fails the run
            walk_errors[bot.name] = repr(error)
            return
        walks[bot.name] = {"seconds": round(time.monotonic() - began, 2), "corrections": len(held),
                           "held_s": round(held[-1] - held[0], 2) if held else 0.0,
                           "last_correction": held[-1] if held else None}

    for bot, (_, _, end) in zip(bots, BOTS):
        thread = threading.Thread(target=walk, args=(bot, end))
        thread.start()
        threads.append(thread)
    for thread in threads:
        thread.join()
    time.sleep(3)                         # the last columns of the walk
    return walks, walk_errors


def route_columns(sendable=None):
    """Every column in view on the routes, from the start points to the
    ends, and those of them not in `sendable`."""
    out = set()
    for _, start, end in BOTS:
        for k in range(0, 101):
            x = start[0] + (end[0] - start[0]) * k / 100
            z = start[2] + (end[2] - start[2]) * k / 100
            out |= view_of(chunk_of(x, z))
        for dx, dz in ((HOP, 0), (-HOP, 0), (0, HOP), (0, -HOP)):
            out |= view_of(chunk_of(start[0] + dx, start[2] + dz))
    return out, (set() if sendable is None else out - sendable)


def prepare(args):
    """Lets vanilla light every chunk on the routes, so that Ferrite sends
    the same columns as vanilla: the world of D10 has unlit chunks
    (``LightPopulated`` 0) next to the south route, and Ferrite cannot light
    them before D12. The bots are placed and walk as in ``run``; nothing is
    dug. The players' files are not kept, so that the bots join at spawn."""
    sys.stdout.reconfigure(encoding="utf-8")
    if args.out.exists():
        raise SystemExit(f"{args.out} exists")
    work = Path(tempfile.mkdtemp(prefix="ferrite-d11-prep-"))
    world = work / "world"
    shutil.copytree(args.world, world)
    _, dark = route_columns(populated(world))
    print(f"unlit or unpopulated on the routes: {len(dark)}", flush=True)
    args.server = "vanilla"
    session = Session(args, world)
    session.start()
    bots, joined = join_all(session)
    to_starts(session, bots, joined)
    walks, walk_errors = walk_all(bots)
    if walk_errors:
        raise SystemExit(f"walk errors: {walk_errors}")
    # Vanilla lit them as they came into view, but chunks of the spawn area
    # stay loaded and are written only once changed: a block at the top,
    # put and taken away, makes vanilla write them (the blocks stay as they
    # were).
    for cx, cz in sorted(dark):
        for block in ("minecraft:stone", "minecraft:air"):
            session.server.command(f"setblock {cx * 16 + 8} 255 {cz * 16 + 8} {block}")
    time.sleep(1)
    mark = len(session.server.log)
    session.server.command("save-all")
    wait_log(session.server, "Saved the world", start=mark)
    leave_all(session, bots)
    session.stop()
    for name in ("playerdata", "stats"):
        shutil.rmtree(world / name, ignore_errors=True)
    _, dark = route_columns(populated(world))
    if dark:
        raise SystemExit(f"still unlit on the routes: {sorted(dark)}")
    shutil.copytree(world, args.out)
    shutil.rmtree(work, ignore_errors=True)
    print(f"every column on the routes is lit: {args.out}")
    return 0


def run(args):
    sys.stdout.reconfigure(encoding="utf-8")
    if args.chunk_delay and args.server != "ferrite":
        raise SystemExit("--chunk-delay is for Ferrite only")
    work = Path(tempfile.mkdtemp(prefix="ferrite-d11-"))
    world = work / "world"
    shutil.copytree(args.world, world)
    session = Session(args, world)
    result = {"server": args.server, "io_threads": args.io_threads if args.server == "ferrite" else None,
              "chunk_delay": args.chunk_delay, "view_distance": VIEW, "bots": len(BOTS)}

    # Run 1: join, start points, dig, walk, save, leave, stop.
    session.start()
    bots, joined = join_all(session)
    print(f"[{args.server}] joined", flush=True)
    walk_from, views = to_starts(session, bots, joined, DELAYED if args.chunk_delay else None)

    digger, watchers = bots[0], bots[1:]
    before = {bot.name: len(bot.changes()) for bot in watchers}
    digger.dig(0, DIG)
    time.sleep(1.2)                       # grass by hand: 18 ticks
    sent = time.monotonic()
    digger.dig(2, DIG)
    seen = {}
    deadline = time.monotonic() + 5
    while len(seen) < len(watchers) and time.monotonic() < deadline:
        for bot in watchers:
            for t, at, value in bot.changes()[before[bot.name]:]:
                if at == DIG and value == 0 and bot.name not in seen:
                    seen[bot.name] = round((bot.started + t - sent) * 1000)
        time.sleep(0.01)
    print(f"[{args.server}] dig seen by {sorted(seen)}", flush=True)

    walk_start = {bot.name: bot.now() for bot in bots}
    walks, walk_errors = walk_all(bots)
    print(f"[{args.server}] walked {walks}", flush=True)

    if walk_errors:
        print(f"[{args.server}] walk errors {walk_errors}", flush=True)
    skip = {DELAYED} if args.chunk_delay else set()
    lags, walk_columns, delayed, entered = [], {}, None, None
    for bot in bots:
        walked = chunk_lag(bot, walk_start[bot.name], walk_from[bot.name], session.sendable, skip)
        lags += walked["lags"].values()
        slowest = sorted(walked["lags"].items(), key=lambda item: -item[1])[:5]
        walk_columns[bot.name] = {"required": walked["required"], "missing": walked["missing"],
                                  "not_sendable": walked["excluded"], "early": walked["early"],
                                  "slowest_ms": [[*c, ms] for c, ms in slowest]}
    reached = {bot.name: bot.at == end for bot, (_, _, end) in zip(bots, BOTS)}
    if args.chunk_delay:
        east = bots[0]
        delayed = next((t for t, packet_id, payload in list(east.frames)
                        if t > walk_start[east.name]
                        and DELAYED in columns_of(packet_id, payload)[0]), None)
        # The first position inside the delayed column the server kept.
        last = walks.get(east.name, {}).get("last_correction") or 0.0
        entered = next((t for t, x, z in east.path
                        if t > last and chunk_of(x, z)[0] == DELAYED[0]), None)
    mark = len(session.server.log)
    session.server.command("save-all")
    wait_log(session.server, "Saved the world", start=mark)
    stopped_at = {bot.name: bot.at for bot in bots}
    unloads = sum(len(bot.columns()[1]) for bot in bots)
    leave_all(session, bots)
    figures, flagged = session.stop()
    result["run1"] = {"join": joined, "tp_view": views, "dig_seen_ms": seen, "walk": walks,
                      "walk_errors": walk_errors, "reached_end": reached,
                      "walk_columns": walk_columns,
                      "chunk_lag_ms": percentiles(lags), "unloads": unloads,
                      "server": figures, "flagged": flagged}
    print(f"[{args.server}] run 1 done", flush=True)

    # Run 2: the same files; every bot back where it stopped, the block air.
    session.start()
    bots, joined = join_all(session)
    back, block = {}, {}
    for bot in bots:
        spawn = joined[bot.name]["spawn"]
        back[bot.name] = all(abs(a - b) < 1e-9 for a, b in zip(spawn, stopped_at[bot.name]))
    # Back to the start points: the broken block comes with the chunks.
    marks = {}
    for bot, (name, start, _) in zip(bots, BOTS):
        marks[name] = len(bot.frames)
        mark = len(bot.teleports)
        session.server.command("tp {} {} {} {}".format(name, *start))
        bot.follow_tp(mark, start)
    for bot, (name, start, _) in zip(bots, BOTS):
        bot.wait_view(expected_view(moved_view(joined[name]["managed"], start), session.sendable))
        after = list(bot.frames)[marks[bot.name]:]
        for _, packet_id, payload in after:
            found = block_in_chunks(packet_id, payload, DIG)
            if found is not None:
                block[bot.name] = found
        if bot.name not in block:
            arrived = [c for _, i, p in after for c in columns_of(i, p)[0]]
            print(f"  {bot.name}: {len(after)} chunk packets after tp, "
                  f"{len(arrived)} columns, dig column in them: "
                  f"{(DIG[0] >> 4, DIG[2] >> 4) in arrived}", flush=True)
    leave_all(session, bots)
    figures, flagged = session.stop()
    result["run2"] = {"join": joined, "back_where_stopped": back,
                      "dig_block_from_chunks": {k: list(v) for k, v in block.items()},
                      "server": figures, "flagged": flagged}
    checks = {
        "dig_seen_by_all": len(seen) == len(watchers),
        "walks_finished": not walk_errors and len(walks) == len(BOTS),
        "every_bot_at_its_end": all(reached.values()),
        "walk_columns_all_came": all(not v["missing"] for v in walk_columns.values()),
        # The same columns as vanilla: none left out as unlit (see `prepare`).
        "walk_columns_all_sendable": all(not v["not_sendable"] for v in walk_columns.values()),
        "walk_history_consistent": all(not v["early"] for v in walk_columns.values()),
        "back_where_stopped": len(back) == len(BOTS) and all(back.values()),
        "block_air_after_restart": len(block) == len(BOTS)
        and all(tuple(v) == (0, 0) for v in block.values()),
        "logs_clean": not result["run1"]["flagged"] and not result["run2"]["flagged"],
    }
    if not args.chunk_delay:
        # The common load: nobody is held, on either server.
        checks["no_corrections"] = all(v["corrections"] == 0 for v in walks.values())
    else:
        held = walks.get("D11Bot1", {})
        checks["east_bot_held"] = held.get("corrections", 0) > 0
        checks["delayed_column_came"] = delayed is not None
        # Inside the delayed column only once it came (a move may cross it
        # in flight).
        checks["east_bot_entered_after_it"] = (delayed is not None and entered is not None
                                               and entered >= delayed - ENTER_SLACK)
        result["run1"]["delayed_column_s"] = round(delayed - walk_start["D11Bot1"], 2) if delayed else None
        result["run1"]["entered_delayed_s"] = (round(entered - walk_start["D11Bot1"], 2)
                                               if entered else None)
    result["checks"] = checks
    ok = all(checks.values())
    if not ok:
        print("Failed checks:", [name for name, passed in checks.items() if not passed])
    result["ok"] = ok
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, indent=1), encoding="utf-8")
    shutil.rmtree(work, ignore_errors=True)
    print(json.dumps(result, indent=1))
    print("RESULT:", "ok" if ok else "FAILED")
    return 0 if ok else 1


def hardware():
    if platform.system() != "Windows":
        return platform.platform()
    script = ("$c=Get-CimInstance Win32_Processor; $m=Get-CimInstance Win32_ComputerSystem; "
              "$d=Get-PhysicalDisk | Select-Object -First 1; "
              "\"$($c.Name.Trim()), $($c.NumberOfCores) cores / $($c.NumberOfLogicalProcessors) threads; "
              "$([math]::Round($m.TotalPhysicalMemory/1GB)) GB RAM; $($d.FriendlyName) ($($d.MediaType))\"")
    out = subprocess.run(["powershell", "-NoProfile", "-Command", script],
                         capture_output=True, text=True)
    return out.stdout.strip() + f"; {platform.platform()}"


def report(args):
    sys.stdout.reconfigure(encoding="utf-8")
    rows = [json.loads(Path(p).read_text(encoding="utf-8")) for p in args.results]

    def label(r):
        if r["server"] == "vanilla":
            return "vanilla 1.7.10"
        return f"Ferrite, {r['io_threads']} I/O" + (", delayed chunk" if r.get("chunk_delay") else "")

    def us(series):
        return f"{series['p50']/1000:.2f} / {series['p95']/1000:.2f} / {series['p99']/1000:.2f}"

    print(f"Hardware: {hardware()}\n")
    print("| Run | Server | TPS | Tick, ms p50 / p95 / p99 | Chunk read, ms | Chunk wait, ms | "
          "Load queue p50 / p95 / p99 / max | Send queue p99 / max | Chunk lag on walk, ms p50 / p95 / p99 |")
    print("|---|---|---|---|---|---|---|---|---|")
    for r in rows:
        for run in ("run1", "run2"):
            s = r[run]["server"]
            lag = r[run].get("chunk_lag_ms")
            cells = [run[-1], label(r), f"{s['tps']:.2f}", us(s["tick_us"])]
            if r["server"] == "ferrite":
                q = s["load_queue"]
                cells += [us(s["chunk_read_us"]), us(s["chunk_wait_us"]),
                          f"{q['p50']} / {q['p95']} / {q['p99']} / {q['max']}",
                          f"{s['send_queue']['p99']} / {s['send_queue']['max']}"]
            else:
                cells += ["—", "—", "—", "—"]
            cells.append(f"{lag['p50']} / {lag['p95']} / {lag['p99']}" if lag else "—")
            print("| " + " | ".join(cells) + " |")

    print()
    print("| Server | First position, ms | Full view after join, ms | After tp, ms | "
          "Walk columns came / required | Block change seen, ms | East bot held | "
          "Back where stopped | Broken block after restart | Rejoin view, ms |")
    print("|---|---|---|---|---|---|---|---|---|---|")
    for r in rows:
        a, b = r["run1"], r["run2"]
        east = a["walk"]["D11Bot1"]
        held = f"{east['held_s']} s, {east['corrections']} corrections" if east["corrections"] else "no"
        cells = [
            label(r),
            str(max(v["first_position_ms"] for v in a["join"].values())),
            str(max(v["view_ms"] for v in a["join"].values())),
            str(max(v["after_tp_ms"] for v in a["tp_view"].values())),
            "{}/{}".format(sum(v["required"] - len(v["missing"]) for v in a["walk_columns"].values()),
                           sum(v["required"] for v in a["walk_columns"].values())),
            str(max(a["dig_seen_ms"].values())),
            held,
            f"{sum(b['back_where_stopped'].values())}/{len(b['back_where_stopped'])}",
            "air" if all(tuple(v) == (0, 0) for v in b["dig_block_from_chunks"].values())
            and len(b["dig_block_from_chunks"]) == r["bots"] else "NOT air",
            str(max(v["view_ms"] for v in b["join"].values())),
        ]
        print("| " + " | ".join(cells) + " |")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("run")
    p.add_argument("server", choices=("ferrite", "vanilla"))
    p.add_argument("--world", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--ferrite", type=Path, default=Path("target/release/ferrite-server.exe"))
    p.add_argument("--io-threads", type=int, default=1)
    p.add_argument("--chunk-delay", action="store_true",
                   help=f"Ferrite: delay column {DELAYED} by {DELAY_MS} ms on the walk (the hold)")
    p.add_argument("--stand", type=Path, default=Path.home() / "Documents" / "ferrite-reference")
    p.add_argument("--agent", type=Path, default=Path(".local/d11/tick-agent.jar"))
    p.set_defaults(func=run)
    p = sub.add_parser("prepare")
    p.add_argument("--world", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--stand", type=Path, default=Path.home() / "Documents" / "ferrite-reference")
    p.add_argument("--agent", type=Path, default=Path(".local/d11/tick-agent.jar"))
    p.set_defaults(func=prepare)
    p = sub.add_parser("report")
    p.add_argument("results", nargs="+")
    p.set_defaults(func=report)
    args = parser.parse_args()
    sys.exit(args.func(args))


if __name__ == "__main__":
    main()
