"""D13 light: the same block changes on vanilla 1.7.10 and on Ferrite, the
light on disk after each.

``light`` runs one server on a copy of a world, a bot stands at the site so
that its chunks are active (vanilla ticks chunks within 7 of a player), and
the steps of ``STEPS`` are typed into the console one after another. After
every step and a pause the server saves (``save-all``) and the region files
are copied, so each step can be compared on its own. The last step writes
the unlit chunks of the D10 world (their light is set as the chunk is
ticked, which vanilla does not write by itself: a block at the top, put and
taken away, marks them changed).

``compare`` reads two such recordings and, per step, compares every chunk
of ``AREA``: block and sky light of every section, the height map,
``LightPopulated`` and the blocks. Run it on two vanilla recordings to see
what vanilla itself varies, then on vanilla and Ferrite.

Only the standard library is used.
"""
import argparse
import gzip
import json
import re
import shutil
import struct
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import anvil_1710 as anvil  # noqa: E402
import trace_d09 as d09  # noqa: E402

VIEW = 10
BOT = (508.5, 4.0, -452.5)     # chunk (31, -29): the site and the unlit chunks are active
X0, Z0 = 512, -449             # a corner: x 511|512 and z -449|-448 are chunk borders
PAUSE = 3.0                    # s after a step: queued light checks run every tick
# The populated square of the D10 world without its edge row (z -22), which vanilla
# populates once it generates the next one (D12).
AREA = [(cx, cz) for cx in range(24, 39) for cz in range(-36, -22)]
UNLIT = [(26, -31), (26, -24), (27, -30), (27, -29), (27, -24), (28, -24), (29, -33),
         (29, -26), (29, -25), (29, -24), (30, -28), (30, -25), (30, -24), (35, -23)]


def setblocks(cells, block):
    return [f"setblock {x} {y} {z} {block}" for x, y, z in cells]


ROOF = [(x, 20, z) for x in range(X0 - 3, X0 + 4) for z in range(Z0 - 3, Z0 + 4)]
PILLAR = [(X0 + 8, y, Z0 - 8) for y in range(4, 41)]
CANOPY = [(X0 + 4 + dx, 8, Z0 + 6 + dz) for dx in range(3) for dz in range(3)]
PIT = [(X0 + 12, y, Z0) for y in (3, 2, 1)]

STEPS = [
    ("glowstone_at_corner", setblocks([(X0, 16, Z0)], "glowstone")),
    ("glowstone_removed", setblocks([(X0, 16, Z0)], "air")),
    ("roof", setblocks(ROOF, "stone")),
    ("glowstone_under_roof", setblocks([(X0, 10, Z0)], "glowstone")),
    ("hole_in_roof", setblocks([(X0, 20, Z0)], "air")),
    ("roof_removed", setblocks([c for c in ROOF if c != (X0, 20, Z0)] + [(X0, 10, Z0)], "air")),
    ("pillar", setblocks(PILLAR, "stone")),
    ("pillar_cut", setblocks(PILLAR[21:], "air")),
    ("torch", ["setblock {} 4 {} torch 5".format(X0 - 7, Z0 - 7)]),
    ("torch_removed", setblocks([(X0 - 7, 4, Z0 - 7)], "air")),
    ("leaves", [f"setblock {x} {y} {z} leaves 4" for x, y, z in CANOPY]),
    ("pit", setblocks(PIT, "air")),
    ("pit_covered", setblocks([(X0 + 12, 4, Z0)], "stone")),
    ("unlit_written", [f"setblock {cx * 16 + 8} 255 {cz * 16 + 8} {b}"
                       for cx, cz in UNLIT for b in ("stone", "air")]),
]

PROPERTIES = d09.S09_PROPERTIES.replace("view-distance=3", f"view-distance={VIEW}").replace(
    "motd=Ferrite D09 S09 reference", "motd=Ferrite D13 reference")


class Vanilla:
    def __init__(self, stand, server_dir):
        self.log = []
        self.proc = subprocess.Popen(
            [str(stand / "java8/bin/java.exe"), "-Xmx1G", "-Dfile.encoding=UTF-8",
             "-Dlog4j.configurationFile=log4j2_17-111.xml",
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


def free_port():
    import socket
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def start(args, work, world):
    """The server of ``args.server`` on ``world``; (server, port)."""
    if args.server == "vanilla":
        for name in ("minecraft_server.1.7.10.jar", "log4j2_17-111.xml", "eula.txt"):
            shutil.copy2(args.stand / "server-s06" / name, work / name)
        port = free_port()
        (work / "server.properties").write_text(
            PROPERTIES.format(port=port, level="world"), encoding="ascii")
        server = Vanilla(args.stand, work)
        wait_log(server, "Done (", timeout=300)
    else:
        server = d09.Ferrite(args.ferrite, world, ["--view-distance", str(VIEW), "--gamemode", "0"])
        port = server.port
        wait_log(server, "Server ready")
    return server, port


def bot_at_site(server, port, watch=()):
    """A bot that joined and stands at ``BOT``, its chunks active."""
    bot = d09.Client(port, "D13Bot", watch=watch)
    bot.wait_teleport(1, timeout=30)
    time.sleep(1.0)
    at = bot.teleports[-1][1]
    bot.echo(at, on_ground=True)
    mark = len(bot.teleports)
    server.command("tp D13Bot {} {} {}".format(*BOT))
    bot.wait_teleport(mark + 1, timeout=30)
    bot.echo(bot.teleports[-1][1], on_ground=True)
    time.sleep(10)                       # the view and the active chunks around the site
    return bot


def save(server):
    mark = len(server.log)
    server.command("save-all")
    wait_log(server, "Saved the world", start=mark)
    time.sleep(0.5)


def light(args):
    sys.stdout.reconfigure(encoding="utf-8")
    if args.out.exists():
        raise SystemExit(f"{args.out} exists")
    work = Path(tempfile.mkdtemp(prefix="ferrite-d13-"))
    world = work / "world"
    shutil.copytree(args.world, world)
    shutil.rmtree(world / "playerdata", ignore_errors=True)
    server, port = start(args, work, world)
    bot = bot_at_site(server, port)

    recorded = []
    for index, (name, commands) in enumerate(STEPS):
        for line in commands:
            server.command(line)
        time.sleep(PAUSE)
        save(server)
        target = args.out / f"{index:02d}-{name}"
        shutil.copytree(world / "region", target / "region")
        recorded.append(name)
        print(f"[{args.server}] {index:02d} {name}", flush=True)
    bot.sock.close()
    server.stop()
    (args.out / "steps.json").write_text(json.dumps({"server": args.server, "steps": recorded,
                                                      "flagged": [l for l in server.log
                                                                  if "exception" in l.lower()]},
                                                     indent=1), encoding="utf-8")
    shutil.rmtree(work, ignore_errors=True)
    return 0

# ------------------------------------------------------------------ scheduled ticks
# TileTicks put into four chunks around the bot before the server starts:
# (source chunk, [(i, x, y, z, t, p or None)]) in file order. The first entry
# of each source stays queued and is its reference: an entry's due time is
# compared as t minus the reference's t. A (30,-29), B (31,-29), C (30,-28),
# D (31,-28); the chunk borders are x 495|496 and z -449|-448.
STONE, SAND, REPEATER, LIT_REPEATER = 1, 12, 93, 94
INJECTED = [
    ((30, -29), [
        (STONE, 481, 70, -460, 100000, 0),       # reference
        (STONE, 482, 70, -460, 100000, 0),       # same time and priority: file order
        (STONE, 483, 70, -460, 100000, -1),      # lower priority first
        (STONE, 494, 70, -460, 100010, 0),       # x 14 of 16: also in B's file
        (STONE, 495, 70, -460, 100020, 0),       # x 15: also in B's file
        (STONE, 493, 70, -460, 100030, 0),       # x 13: only here
        (STONE, 485, 70, -450, 100040, 0),       # z 14: also in C's file
        (STONE, 494, 70, -449, 100050, 0),       # corner (14, 15): B, C and D
        (STONE, 486, 70, -460, 100060, 2),
        (STONE, 486, 70, -460, 5, 0),            # same block and place: dropped
        (REPEATER, 487, 70, -460, 100070, 0),
        (LIT_REPEATER, 487, 70, -460, 100080, 0),  # the other repeater form: dropped
        (SAND, 487, 70, -460, 100090, 0),        # another block at that place: kept
        (STONE, 488, 300, -460, 100100, 0),      # above the world: kept
        (STONE, 488, -1, -460, 100110, 0),       # below the world: kept
        (0, 489, 70, -460, 100120, 0),           # air: due at once, gone
        (300, 489, 71, -460, 100130, 0),         # unknown ID (air): gone
        (STONE, 490, 70, -460, -5, 0),           # overdue: runs, gone
        (STONE, 490, 71, -460, 0, 0),            # due: runs, gone
        (STONE, 491, 70, -460, 100140, None),    # no p: priority 0
    ]),
    ((31, -29), [
        (STONE, 500, 70, -460, 200000, 0),       # reference
        (STONE, 496, 70, -460, 200005, 0),       # x 0: only here, not in A's file
        (STONE, 510, 70, -460, 200010, 0),       # x 14: also in (32, -29)'s file
        (STONE, 497, 70, -449, 200020, 0),       # z 15: also in D's file
    ]),
    ((30, -28), [
        (STONE, 481, 70, -440, 300000, 0),       # reference
        (STONE, 494, 70, -447, 300010, 0),       # x 14: also in D's file
    ]),
    ((31, -28), [
        (STONE, 500, 70, -440, 400000, 0),       # reference
    ]),
]
# Chunks changed before each save so that it writes them (a save writes
# changed chunks only): the four sources, the chunks their windows reach,
# and two below them, which must get no TileTicks.
WRITTEN = [(30, -29), (31, -29), (30, -28), (31, -28), (32, -29), (29, -29), (30, -30)]
SAVES = 2           # saves in the first run, SAVE_GAP s apart
SAVE_GAP = 5.0


def inject_ticks(world):
    by_region = {}
    for (cx, cz), entries in INJECTED:
        by_region.setdefault(anvil.region_file_name(cx, cz), []).append(((cx, cz), entries))
    for name, sources in by_region.items():
        path = world / "region" / name
        region = anvil.read_region(path.read_bytes())
        for (cx, cz), entries in sources:
            blob = region[anvil.chunk_index(cx, cz)]
            root_name, root = anvil.nbt_decode(blob.nbt)
            items = []
            for i, x, y, z, t, p in entries:
                tag = {k: anvil.Tag(anvil.INT, v) for k, v in
                       (("i", i), ("x", x), ("y", y), ("z", z), ("t", t))}
                if p is not None:
                    tag["p"] = anvil.Tag(anvil.INT, p)
                items.append(anvil.Tag(anvil.COMPOUND, tag))
            root["Level"].value["TileTicks"] = anvil.Tag(anvil.LIST, (anvil.COMPOUND, items))
            blob.nbt = anvil.nbt_encode(root_name, root)
        path.write_bytes(anvil.write_region(region))


def level_clock(world):
    _, root = anvil.nbt_decode(gzip.decompress((world / "level.dat").read_bytes()))
    data = root["Data"]
    return data["Time"].value, data["DayTime"].value


def snapshot(server, world, target):
    for cx, cz in WRITTEN:
        for block in ("stone", "air"):
            server.command(f"setblock {cx * 16 + 8} 255 {cz * 16 + 8} {block}")
    time.sleep(1.0)
    save(server)
    shutil.copytree(world / "region", target / "region")
    shutil.copy2(world / "level.dat", target / "level.dat")


def ticks(args):
    """Runs the scheduled-tick scenario: SAVES saves, a restart, one more."""
    sys.stdout.reconfigure(encoding="utf-8")
    if args.out.exists():
        raise SystemExit(f"{args.out} exists")
    work = Path(tempfile.mkdtemp(prefix="ferrite-d13t-"))
    world = work / "world"
    shutil.copytree(args.world, world)
    shutil.rmtree(world / "playerdata", ignore_errors=True)
    inject_ticks(world)
    clocks, flagged = {"start": level_clock(world)}, []
    names = []
    for run in range(2):
        server, port = start(args, work, world)
        bot = bot_at_site(server, port, watch={0x03})
        for k in range(SAVES if run == 0 else 1):
            if k:
                time.sleep(SAVE_GAP)
            name = f"{len(names):02d}-run{run + 1}-save{k + 1}"
            snapshot(server, world, args.out / name)
            names.append(name)
            print(f"[{args.server}] {name}", flush=True)
        bot.sock.close()
        server.stop()
        flagged += [line for line in server.log if "exception" in line.lower()]
        clocks[f"stop{run + 1}"] = level_clock(world)
        updates = [(at, *struct.unpack(">qq", payload)) for at, _, payload in bot.frames]
        clocks[f"time_updates{run + 1}"] = updates
    (args.out / "steps.json").write_text(json.dumps(
        {"server": args.server, "steps": names, "clocks": clocks, "flagged": flagged},
        indent=1), encoding="utf-8")
    shutil.rmtree(work, ignore_errors=True)
    return 0


def tick_lists(snapshot_dir):
    """{chunk: TileTicks list or None (no tag)} of the WRITTEN chunks, and the
    world age at the save."""
    found, _ = tick_lists_of(snapshot_dir, WRITTEN)
    age, _ = level_clock(snapshot_dir)
    return found, age


def source_of():
    """{(i, x, y, z): (source, injected t)} of the entries that stay queued,
    and {source: reference (i, x, y, z)}."""
    out, refs = {}, {}
    for source, entries in INJECTED:
        refs[source] = entries[0][:4]
        for i, x, y, z, t, _ in entries:
            out.setdefault((i, x, y, z), (source, t))
    return out, refs


def normalized(snapshot_dir):
    """Per written chunk: the list as (i, x, y, z, p, due time minus the due
    time of its source's reference); None where the file has no TileTicks.
    Also {entry: absolute due time} for the checks across saves."""
    lists, age = tick_lists(snapshot_dir)
    sources, refs = source_of()
    due = {}
    for entries in lists.values():
        for e in entries or ():
            due[(e["i"], e["x"], e["y"], e["z"])] = e["t"] + age
    out = {}
    for pos in WRITTEN:
        entries = lists.get(pos)
        if entries is None:
            out[pos] = None
            continue
        rows = []
        for e in entries:
            key = (e["i"], e["x"], e["y"], e["z"])
            source = sources.get(key, (None,))[0]
            ref = due.get(refs.get(source))
            rows.append((*key, e["p"], None if ref is None else e["t"] + age - ref))
        out[pos] = rows
    return out, due


def expected_lists():
    """What vanilla's rules give for each WRITTEN chunk from INJECTED."""
    queued = {}
    for source, entries in INJECTED:
        ref_t = entries[0][4]
        for i, x, y, z, t, p in entries:
            known = i in (STONE, SAND, REPEATER, LIT_REPEATER)
            if not known or t <= 0:
                continue
            same = {REPEATER: (REPEATER, LIT_REPEATER), LIT_REPEATER: (REPEATER, LIT_REPEATER)}
            if any(k[1:4] == (x, y, z) and k[0] in same.get(i, (i,)) for k in queued):
                continue
            # The t values of the sources lie 100000 apart: load times do not
            # reorder them.
            queued[(i, x, y, z)] = (t, p or 0, len(queued), t - ref_t)
    out = {}
    for cx, cz in WRITTEN:
        inside = [(k, v) for k, v in queued.items()
                  if cx * 16 - 2 <= k[1] < cx * 16 + 16 and cz * 16 - 2 <= k[3] < cz * 16 + 16]
        inside.sort(key=lambda kv: kv[1][:3])
        out[(cx, cz)] = [(*k, v[1], v[3]) for k, v in inside] or None
    return out


def compare_ticks(args):
    """Each recording against the expected lists and the other recording."""
    sys.stdout.reconfigure(encoding="utf-8")
    problems = []
    expected = expected_lists()
    runs = {}
    for rec in (args.a, args.b):
        meta = json.loads((rec / "steps.json").read_text(encoding="utf-8"))
        snaps = [normalized(rec / step) for step in meta["steps"]]
        runs[rec] = (meta, snaps)
        for step, (lists, _) in zip(meta["steps"], snaps):
            for pos in WRITTEN:
                got = [tuple(r) for r in lists[pos]] if lists[pos] is not None else None
                want = expected[pos]
                if got != want:
                    problems.append((rec.name, step, pos, "expected", want, "got", got))
        # The first run's saves: every entry keeps its due time.
        first = [d for step, (_, d) in zip(meta["steps"], snaps) if "-run1-" in step]
        for later in first[1:]:
            moved = {k: (first[0][k], later.get(k)) for k in first[0] if later.get(k) != first[0][k]}
            if moved:
                problems.append((rec.name, "due times moved between saves", moved))
        clocks = meta["clocks"]
        for run in (1, 2):
            # The first goes as the player enters the world, between two
            # of the every-20-ticks ones.
            updates = clocks[f"time_updates{run}"]
            periodic = updates[1:]
            steps = {b - a for (_, a, _), (_, b, _) in zip(periodic, periodic[1:])}
            offsets = {day - age for _, age, day in updates}
            if steps != {20} or len(offsets) != 1:
                problems.append((rec.name, f"Time Update run {run}", sorted(steps), sorted(offsets)))
            print(f"{rec.name}: run {run}: {len(updates)} Time Updates, age steps {sorted(steps)}, "
                  f"DayTime - Time {sorted(offsets)}")
        start, stop1, stop2 = clocks["start"], clocks["stop1"], clocks["stop2"]
        print(f"{rec.name}: level.dat Time/DayTime start {start}, after run 1 {stop1}, after run 2 {stop2}")
        if not (start[0] < stop1[0] < stop2[0]) or len({c[1] - c[0] for c in (start, stop1, stop2)}) != 1:
            problems.append((rec.name, "level.dat clock", start, stop1, stop2))
        # Vanilla's first start reports its missing ops and ban lists, and
        # the bot leaving by closing its socket.
        flagged = [line for line in meta["flagged"]
                   if not re.search(r"FileNotFoundException: [\w-]+\.json|D13Bot lost connection", line)]
        if flagged:
            problems.append((rec.name, "exceptions", flagged[:3]))
    for problem in problems:
        print("  ", problem)
    print("RESULT:", "ok" if not problems else f"{len(problems)} problems")
    return 0 if not problems else 1



# ---------------------------------------------------------------- neighbour order
# Vanilla only: Ferrite has no block that reacts to a neighbour yet (D14).
# Still lava turns into flowing lava when a neighbour changes and schedules
# an update 30 ticks on; the six around one cell are not next to each other,
# so only the change in the middle reaches them, and their TileTicks, saved
# within the 30 ticks, come in the order they heard of it (same time and
# priority: creation order).
CENTRE = (504, 72, -456)        # chunk (31, -29), x and z 8 of 16


def neighbors(args):
    sys.stdout.reconfigure(encoding="utf-8")
    if args.out.exists():
        raise SystemExit(f"{args.out} exists")
    args.server = "vanilla"
    work = Path(tempfile.mkdtemp(prefix="ferrite-d13n-"))
    world = work / "world"
    shutil.copytree(args.world, world)
    shutil.rmtree(world / "playerdata", ignore_errors=True)
    server, port = start(args, work, world)
    bot = bot_at_site(server, port)
    x, y, z = CENTRE
    offsets = [(-1, 0, 0), (1, 0, 0), (0, -1, 0), (0, 1, 0), (0, 0, -1), (0, 0, 1)]
    # Placed in another order than vanilla notifies them.
    for dx, dy, dz in reversed(offsets):
        server.command(f"setblock {x + dx} {y + dy} {z + dz} lava")
    time.sleep(1.0)
    mark = len(server.log)
    server.command(f"setblock {x} {y} {z} stone")
    server.command("save-all")
    wait_log(server, "Saved the world", start=mark)
    # Vanilla writes the chunks it saved on its I/O thread, a little later;
    # their contents are those of the save.
    time.sleep(2.0)
    shutil.copytree(world / "region", args.out / "region")
    bot.sock.close()
    server.stop()
    (args.out / "server.log").write_text("\n".join(server.log), encoding="utf-8")
    found, _ = tick_lists_of(args.out, [(x >> 4, z >> 4)])
    entries = found[(x >> 4, z >> 4)] or []
    order = [(e["x"] - x, e["y"] - y, e["z"] - z) for e in entries if e["i"] == 10]
    result = {"order": order, "t": [e["t"] for e in entries], "p": [e["p"] for e in entries]}
    (args.out / "neighbors.json").write_text(json.dumps(result), encoding="utf-8")
    print("flowing lava TileTicks, as offsets from the changed cell:", order)
    print("t:", result["t"], "p:", result["p"])
    print("RESULT:", "vanilla order x-1, x+1, y-1, y+1, z-1, z+1" if order == offsets
          else "another order")
    return 0 if order == offsets else 1


def tick_lists_of(snapshot_dir, wanted):
    found = {}
    for path in (snapshot_dir / "region").glob("r.*.*.mca"):
        rx, rz = (int(p) for p in path.name.split(".")[1:3])
        for index, blob in anvil.read_region(path.read_bytes()).items():
            pos = (rx * 32 + index % 32, rz * 32 + index // 32)
            if pos in wanted:
                _, root = anvil.nbt_decode(blob.nbt)
                chunk = anvil.LegacyChunk(root)
                found[pos] = chunk.tile_ticks() if chunk.level.get("TileTicks") else None
    return found, None


def chunks(region_dir):
    """{(cx, cz): LegacyChunk} of AREA in one snapshot."""
    out, wanted = {}, set(AREA)
    for path in region_dir.glob("r.*.*.mca"):
        rx, rz = (int(p) for p in path.name.split(".")[1:3])
        for index, blob in anvil.read_region(path.read_bytes()).items():
            pos = (rx * 32 + index % 32, rz * 32 + index // 32)
            if pos in wanted:
                _, root = anvil.nbt_decode(blob.nbt)
                out[pos] = anvil.LegacyChunk(root)
    return out


def section_bytes(chunk, y, name):
    sec = chunk._sections.get(y)
    if sec is None or sec.get(name) is None:
        return None
    return bytes(sec[name].value)


def nibble_diffs(a, b, cx, cz, y):
    """World positions where two nibble arrays differ, with both values."""
    out = []
    for i in range(4096):
        va = a[i >> 1] >> 4 * (i & 1) & 15
        vb = b[i >> 1] >> 4 * (i & 1) & 15
        if va != vb:
            x, z, yy = i & 15, i >> 4 & 15, i >> 8
            out.append(((cx * 16 + x, y * 16 + yy, cz * 16 + z), va, vb))
    return out


def compare_chunk(a, b, pos):
    cx, cz = pos
    found = {"sky": [], "block": [], "blocks": 0, "sections": [], "height": [], "flags": []}
    for name in ("TerrainPopulated", "LightPopulated"):
        va, vb = a.level.get(name), b.level.get(name)
        va, vb = va.value if va else None, vb.value if vb else None
        if va != vb:
            found["flags"].append((name, va, vb))
    ha, hb = a.level.get("HeightMap"), b.level.get("HeightMap")
    if ha and hb:
        found["height"] = [(cx * 16 + i % 16, cz * 16 + i // 16, x, y)
                           for i, (x, y) in enumerate(zip(ha.value, hb.value)) if x != y]
    for y in sorted(set(a.section_ys()) | set(b.section_ys())):
        if (y in a._sections) != (y in b._sections):
            found["sections"].append((y, y in a._sections, y in b._sections))
            continue
        for key, name in (("sky", "SkyLight"), ("block", "BlockLight")):
            sa, sb = section_bytes(a, y, name), section_bytes(b, y, name)
            if sa != sb:
                found[key] += nibble_diffs(sa, sb, cx, cz, y)
        for name in ("Blocks", "Data"):
            if section_bytes(a, y, name) != section_bytes(b, y, name):
                found["blocks"] += 1
    return found


def compare(args):
    sys.stdout.reconfigure(encoding="utf-8")
    steps_a = json.loads((args.a / "steps.json").read_text(encoding="utf-8"))["steps"]
    steps_b = json.loads((args.b / "steps.json").read_text(encoding="utf-8"))["steps"]
    if steps_a != steps_b:
        raise SystemExit("the recordings have different steps")
    report, total, blocks = [], 0, 0
    for index, name in enumerate(steps_a):
        step = f"{index:02d}-{name}"
        ca, cb = chunks(args.a / step / "region"), chunks(args.b / step / "region")
        row = {"step": step, "sky": 0, "block": 0, "height": 0, "flags": [], "sections": [],
               "blocks": 0, "missing": sorted(set(ca) ^ set(cb)), "examples": []}
        for pos in sorted(set(ca) & set(cb)):
            found = compare_chunk(ca[pos], cb[pos], pos)
            row["sky"] += len(found["sky"])
            row["block"] += len(found["block"])
            row["height"] += len(found["height"])
            row["blocks"] += found["blocks"]
            row["flags"] += [(pos, *f) for f in found["flags"]]
            row["sections"] += [(pos, *s) for s in found["sections"]]
            for kind in ("sky", "block"):
                row["examples"] += [(kind, *d) for d in found[kind][:3]]
            row["examples"] += [("height", *h) for h in found["height"][:3]]
        row["examples"] = row["examples"][:12]
        # Blocks are counted apart: vanilla's random ticks turn grass to dirt
        # and back (D14), which Ferrite does not do yet.
        bad = row["sky"] + row["block"] + row["height"] + len(row["flags"]) \
            + len(row["sections"]) + len(row["missing"])
        total += bad
        blocks += row["blocks"]
        report.append(row)
        print(f"{step:28} sky {row['sky']:5} block {row['block']:5} height {row['height']:4} "
              f"blocks {row['blocks']:3} flags {len(row['flags']):3} sections {len(row['sections'])} "
              f"missing {len(row['missing'])}")
        for example in row["examples"][:6]:
            print("    ", example)
    if args.out:
        args.out.write_text(json.dumps(report, indent=1), encoding="utf-8")
    light = "light same" if total == 0 else f"{total} light differences"
    print(f"RESULT: {light}; sections with other blocks or data: {blocks}")
    return 0 if total == 0 else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    sub = parser.add_subparsers(dest="command", required=True)
    p = sub.add_parser("light")
    p.add_argument("server", choices=("ferrite", "vanilla"))
    p.add_argument("--world", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--ferrite", type=Path, default=Path("target/release/ferrite-server.exe"))
    p.add_argument("--stand", type=Path, default=Path.home() / "Documents" / "ferrite-reference")
    p.set_defaults(func=light)
    p = sub.add_parser("ticks")
    p.add_argument("server", choices=("ferrite", "vanilla"))
    p.add_argument("--world", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--ferrite", type=Path, default=Path("target/release/ferrite-server.exe"))
    p.add_argument("--stand", type=Path, default=Path.home() / "Documents" / "ferrite-reference")
    p.set_defaults(func=ticks)
    p = sub.add_parser("neighbors")
    p.add_argument("--world", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    p.add_argument("--stand", type=Path, default=Path.home() / "Documents" / "ferrite-reference")
    p.set_defaults(func=neighbors)
    p = sub.add_parser("compare-ticks")
    p.add_argument("a", type=Path)
    p.add_argument("b", type=Path)
    p.set_defaults(func=compare_ticks)
    p = sub.add_parser("compare")
    p.add_argument("a", type=Path)
    p.add_argument("b", type=Path)
    p.add_argument("--out", type=Path)
    p.set_defaults(func=compare)
    args = parser.parse_args()
    sys.exit(args.func(args))


if __name__ == "__main__":
    main()
