"""D10 block changes: record a vanilla 1.7.10 client breaking and placing
blocks, with a second client watching, and keep the saved world.

``record`` runs the vanilla dedicated server on a fresh S09-like world
(flat, seed 909) behind the logging proxy of ``trace_d09``. A bot joins
directly as the second client and keeps every Block Change it receives.
The player, led by chat prompts, breaks blocks in survival (one of them
on a chunk border), then places and breaks in creative. The world is
copied after ``save-all`` before and after the changes, and once more
after the player left and the server stopped (player data included).

``replay`` plays the recorded client packets to Ferrite on the stopped
vanilla world, with the planks put back by ``setblock``, in two runs: the
survival breaks, a stop and a restart in creative, then the placing and the
creative breaks. A bot watches as the second client in both runs. The
script compares what the watcher saw with what vanilla's watcher saw, the
changed chunks on disk with vanilla's after ``save-all`` and after the
stop (whole chunk NBT, unknown tags included), and the player files.

``observe`` is the second client of the manual check: a bot that prints
every block change it gets and keeps the positions in a file. On the next
run it reads those blocks from the chunks the server sends.

Only the standard library is used.
"""
import argparse
import gzip
import json
import shutil
import struct
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import anvil_1710 as anvil  # noqa: E402
import trace_d09 as d09  # noqa: E402

S2C_BLOCK_CHANGE, S2C_MULTI_BLOCK_CHANGE = 0x23, 0x22
C2S_DIGGING, C2S_PLACEMENT, C2S_HELD_ITEM, C2S_CREATIVE = 0x07, 0x08, 0x09, 0x10

PROPERTIES = d09.S09_PROPERTIES.replace("motd=Ferrite D09 S09 reference", "motd=Ferrite D10 reference")

PLAYER_AT = (476.5, 4.0, -540.5)
NEAR = (478, 4, -538)        # survival: break planks
EAST = (480, 4, -542)        # chunk 30, next to WEST across the border
WEST = (479, 4, -542)        # chunk 29
PLANKS, STONE = 5, 1


def block_change(payload):
    x, y, z = struct.unpack(">iBi", payload[:9])
    block, offset = d09.read_varint(payload, 9)
    return (x, y, z), block, payload[offset]


def changes(bot):
    out = []
    for when, packet_id, payload in list(bot.frames):
        if packet_id == S2C_BLOCK_CHANGE:
            at, block, meta = block_change(payload)
            out.append({"t": round(when, 4), "at": at, "block": block, "meta": meta})
        else:
            out.append({"t": round(when, 4), "multi": payload.hex()})
    return out


def record(args):
    sys.stdout.reconfigure(encoding="utf-8")
    stand = args.stand
    server_dir = stand / "server-d10"
    server_dir.mkdir(exist_ok=True)
    for name in ("minecraft_server.1.7.10.jar", "log4j2_17-111.xml", "eula.txt"):
        shutil.copy2(stand / "server-s06" / name, server_dir / name)
    shutil.rmtree(server_dir / args.level, ignore_errors=True)
    for name in ("ops.json", "whitelist.json", "banned-players.json"):
        (server_dir / name).unlink(missing_ok=True)
    (server_dir / "server.properties").write_text(
        PROPERTIES.format(port=args.upstream, level=args.level), encoding="ascii")

    trace = d09.Trace()
    vanilla = d09.Vanilla(stand, server_dir, trace)
    vanilla.wait_log("Done (")
    for at in (NEAR, WEST, EAST):
        vanilla.command("setblock {} {} {} minecraft:planks".format(*at))
    out = args.out

    def snapshot(suffix):
        start = len(vanilla.log)
        vanilla.command("save-all")
        vanilla.wait_log_after("Saved the world", start)
        target = out.with_suffix(suffix)
        shutil.rmtree(target, ignore_errors=True)
        shutil.copytree(server_dir / args.level, target)

    snapshot(".before")

    bot = d09.Client(args.upstream, "Observer", watch=(S2C_BLOCK_CHANGE, S2C_MULTI_BLOCK_CHANGE))
    threading.Thread(target=lambda: d09.asyncio.run(d09.proxy(trace, args.listen, args.upstream)),
                     daemon=True).start()
    print(f"Join '127.0.0.1:{args.listen}' in the client as {args.name}.", flush=True)
    vanilla.wait_log(f"{args.name} joined the game", timeout=1800)
    player = args.name

    def say(text):
        vanilla.command(f"say {text}")
        print("  >", text, flush=True)

    def step(title):
        trace.add("step", title=title)
        print(title, flush=True)

    def wait_block(at, block):
        def seen():
            return any(c.get("at") == at and c.get("block") == block for c in changes(bot))
        d09.wait_until(seen, timeout=900)

    time.sleep(3)
    vanilla.command(f"gamemode 0 {player}")
    vanilla.command("tp {} {} {} {}".format(player, *PLAYER_AT))
    step("break near")
    say("Шаг 1 из 4. Рядом на юго-востоке стоят доски. Сломай их рукой.")
    wait_block(NEAR, 0)
    step("break east")
    say("Шаг 2 из 4. На северо-востоке две доски вплотную. Сломай дальнюю, восточную.")
    wait_block(EAST, 0)
    step("place east")
    vanilla.command(f"gamemode 1 {player}")
    vanilla.command(f"give {player} stone 64")
    say("Шаг 3 из 4. Теперь creative, в руке камень. Поставь камень на восточную сторону "
        "оставшихся досок, на место сломанной.")
    wait_block(EAST, STONE)
    step("break west")
    say("Шаг 4 из 4. Сломай оставшиеся доски (одним ударом в creative).")
    wait_block(WEST, 0)
    time.sleep(1)
    snapshot(".after")
    step("done")
    say("Готово, спасибо! Отойди на пару шагов, потом отключайся (Esc - Disconnect).")
    d09.wait_until(lambda: not trace.connected, timeout=900)
    time.sleep(1)
    vanilla.command("stop")
    vanilla.proc.wait(60)
    final = out.with_suffix(".world")
    shutil.rmtree(final, ignore_errors=True)
    shutil.copytree(server_dir / args.level, final)

    out.write_text(json.dumps({"name": player, "events": trace.events,
                               "observer": changes(bot)}), encoding="utf-8")
    print(f"trace: {len(trace.events)} events -> {out}")
    for change in changes(bot):
        print("  observer:", change)


REPLAYED = (0x03, 0x04, 0x05, 0x06, C2S_DIGGING, C2S_PLACEMENT, C2S_HELD_ITEM, 0x0A, 0x0B,
            C2S_CREATIVE)
OBSERVER_AT = (460.5, 4.0, -539.5)
CHANGED = (NEAR, WEST, EAST)


def observed(bot, since):
    """Block changes a bot saw after `since`: [(x, y, z), id]."""
    out = []
    for when, packet_id, payload in list(bot.frames):
        if when < since:
            continue
        if packet_id == S2C_BLOCK_CHANGE:
            at, block, _ = block_change(payload)
            out.append((at, block))
        elif packet_id == S2C_MULTI_BLOCK_CHANGE:
            cx, cz, count = struct.unpack(">iih", payload[:10])
            for i in range(count):
                pos, block = struct.unpack(">HH", payload[14 + 4 * i:18 + 4 * i])
                at = (cx * 16 + (pos >> 12), pos & 0xFF, cz * 16 + (pos >> 8 & 15))
                out.append((at, block >> 4))
    return out


def chunk_nbt(world, cx, cz):
    data = (Path(world) / "region" / anvil.region_file_name(cx, cz)).read_bytes()
    blob = anvil.read_region(data).get(anvil.chunk_index(cx, cz))
    return anvil.nbt_decode(blob.nbt)[1] if blob else None


def cells(world):
    """(id, meta, block light, sky light) around each changed block, and
    the height map of those columns."""
    out = {}
    for x, y, z in CHANGED:
        level = chunk_nbt(world, x >> 4, z >> 4)["Level"].value
        out[("height", x, z)] = level["HeightMap"].value[(z & 15) * 16 + (x & 15)]
        for dx, dy, dz in ((0, 0, 0), (1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)):
            at = (x + dx, y + dy, z + dz)
            lv = chunk_nbt(world, at[0] >> 4, at[2] >> 4)["Level"].value
            out[at] = None
            for section in lv["Sections"].value[1]:
                sec = section.value
                if sec["Y"].value == at[1] >> 4:
                    i = (at[1] & 15) * 256 + (at[2] & 15) * 16 + (at[0] & 15)
                    nib = lambda arr: (arr[i // 2] >> (4 * (i % 2))) & 15  # noqa: E731
                    out[at] = (sec["Blocks"].value[i] & 255, nib(sec["Data"].value),
                               nib(sec["BlockLight"].value), nib(sec["SkyLight"].value))
    return out


def player_file(world, name):
    path = Path(world) / "playerdata" / (d09_uuid(name) + ".dat")
    return anvil.nbt_decode(gzip.decompress(path.read_bytes()))[1].value


def d09_uuid(name):
    import hashlib
    import uuid
    raw = bytearray(hashlib.md5(("OfflinePlayer:" + name).encode()).digest())
    raw[6] = raw[6] & 0x0F | 0x30
    raw[8] = raw[8] & 0x3F | 0x80
    return str(uuid.UUID(bytes=bytes(raw)))


def replay(args):
    sys.stdout.reconfigure(encoding="utf-8")
    recorded = json.loads(args.trace.read_text(encoding="utf-8"))
    name = recorded["name"]
    events = recorded["events"]
    tp_at = next(i for i, e in enumerate(events)
                 if e["kind"] == "console" and e["command"].startswith(f"tp {name} "))
    creative_at = next(i for i, e in enumerate(events)
                       if e["kind"] == "console" and e["command"] == f"gamemode 1 {name}")
    vanilla_seen = [(tuple(c["at"]), c["block"]) for c in recorded["observer"]
                    if "at" in c and tuple(c["at"]) in CHANGED]

    work = Path(tempfile.mkdtemp(prefix="ferrite-d10-replay-"))
    world = work / "world"
    shutil.copytree(args.trace.with_suffix(".world"), world)
    shutil.rmtree(world / "playerdata", ignore_errors=True)
    start_nbt = {c: chunk_nbt(world, *c) for c in ((29, -34), (30, -34))}
    failures = []

    def check(ok, what):
        print(("  ok   " if ok else "  FAIL ") + what)
        if not ok:
            failures.append(what)

    def play(ferrite, client, window, on_console=None):
        t0 = window[0]["t"]
        began = time.monotonic()
        paused = 0.0
        for event in window:
            due = began + paused + (event["t"] - t0) / args.speed
            delay = due - time.monotonic()
            if delay > 0:
                time.sleep(delay)
            if event["kind"] == "packet" and event["dir"] == "c2s" and event["id"] in REPLAYED:
                client.send(d09.frame(event["id"], bytes.fromhex(event["data"])))
            elif event["kind"] == "console" and on_console:
                waited = time.monotonic()
                on_console(event["command"])
                paused += time.monotonic() - waited
            elif event["kind"] == "step":
                print(f"step: {event['title']}", flush=True)

    def last_position(window):
        for event in reversed(window):
            if event["kind"] == "packet" and event["dir"] == "c2s" and event["id"] in (0x04, 0x06):
                x, y, _, z = struct.unpack(">dddd", bytes.fromhex(event["data"])[:32])
                return (x, y, z)

    watch = (S2C_BLOCK_CHANGE, S2C_MULTI_BLOCK_CHANGE)
    # Run 1, survival: put the planks back, break two of them.
    ferrite = d09.Ferrite(args.ferrite, world, ["--view-distance", "3", "--gamemode", "0"])
    try:
        observer = d09.Client(ferrite.port, "Observer", watch=watch)
        observer.echo(observer.wait_teleport(1))
        time.sleep(0.5)
        ferrite.command("tp Observer {} {} {}".format(*OBSERVER_AT))
        observer.echo(observer.wait_teleport(2), on_ground=True)
        time.sleep(2.0)
        for at in CHANGED:
            ferrite.command("setblock {} {} {} minecraft:planks".format(*at))
        time.sleep(0.5)
        client = d09.Client(ferrite.port, name, watch=watch)
        client.echo(client.wait_teleport(1))
        time.sleep(0.5)
        ferrite.command("tp {} {} {} {}".format(name, *PLAYER_AT))
        client.echo(client.wait_teleport(2), on_ground=True)
        time.sleep(2.0)
        since = time.monotonic() - observer.started
        window = events[tp_at + 1:creative_at]
        play(ferrite, client, window)
        time.sleep(1.0)
        seen = observed(observer, since)
        run1_corrections = client.teleports[2:]
    finally:
        ferrite.stop()
    run1_log = ferrite.log
    saved = player_file(world, name)["Pos"].value[1]
    expected = last_position(window)
    print("run 1 (survival)")
    check(not run1_corrections, f"no corrections ({len(run1_corrections)})")
    check([round(t.value, 9) for t in saved] == [round(v, 9) for v in expected],
          f"position saved on stop: {[t.value for t in saved]}")

    # Run 2, creative: the player comes back where it was, places stone and
    # breaks both blocks.
    ferrite = d09.Ferrite(args.ferrite, world, ["--view-distance", "3", "--gamemode", "1"])
    mid = work / "mid"
    try:
        observer = d09.Client(ferrite.port, "Observer", watch=watch)
        back_observer = observer.wait_teleport(1)
        observer.echo(back_observer, on_ground=True)
        client = d09.Client(ferrite.port, name, watch=watch)
        back = client.wait_teleport(1)
        client.echo(back, on_ground=True)
        time.sleep(2.0)
        # Vanilla's `give` put the stone in hotbar slot 0 (window slot 36).
        stone = struct.pack(">hbhh", 1, 64, 0, -1)
        client.send(d09.frame(C2S_CREATIVE, struct.pack(">h", 36) + stone))
        client.send(d09.frame(C2S_HELD_ITEM, struct.pack(">h", 0)))
        time.sleep(0.5)
        since2 = time.monotonic() - observer.started

        def console(command):
            if command == "save-all":
                start = len(ferrite.log)
                ferrite.command("save-all")
                d09.wait_until(lambda: any("Saved the world" in line for line in ferrite.log[start:]),
                               timeout=30)
                shutil.copytree(world, mid)

        play(ferrite, client, events[creative_at + 1:], console)
        time.sleep(1.0)
        seen += observed(observer, since2)
        run2_corrections = client.teleports[1:]
        client.sock.close()
        d09.wait_until(lambda: any(f"{name} left the game" in line for line in ferrite.log), timeout=10)
        time.sleep(0.5)
    finally:
        ferrite.stop()

    print("run 2 (creative, after a restart)")
    check(all(abs(a - b) < 1e-9 for a, b in zip(back, [t.value for t in saved])),
          f"player back at the saved position {back}")
    check(back_observer == OBSERVER_AT, f"observer back at {back_observer}")
    check(not run2_corrections, f"no corrections ({len(run2_corrections)})")
    print("observer")
    check(seen == vanilla_seen, f"block changes {seen} (vanilla {vanilla_seen})")
    print("disk")
    check(mid.exists() and cells(mid) == cells(args.trace.with_suffix(".after")),
          "after save-all: blocks, light and height map as vanilla's .after")
    check(cells(world) == cells(args.trace.with_suffix(".world")),
          "after stop: blocks, light and height map as vanilla's final world")
    for chunk, before in start_nbt.items():
        check(chunk_nbt(world, *chunk) == before,
              f"chunk {chunk}: whole NBT as vanilla's after stop (unknown tags kept)")
    final = player_file(world, name)
    vanilla_final = player_file(args.trace.with_suffix(".world"), name)
    pos = [t.value for t in final["Pos"].value[1]]
    vanilla_pos = [t.value for t in vanilla_final["Pos"].value[1]]
    check(all(abs(a - b) < 1e-6 for a, b in zip(pos, vanilla_pos)),
          f"player file Pos {pos} (vanilla {vanilla_pos})")
    rotation = [t.value for t in final["Rotation"].value[1]]
    vanilla_rotation = [t.value for t in vanilla_final["Rotation"].value[1]]
    check(rotation == vanilla_rotation, f"player file Rotation {rotation} (vanilla {vanilla_rotation})")
    flagged = [line for line in run1_log + ferrite.log
               if any(w in line for w in ("moved wrongly", "moved too quickly", "kicked", "failed:", "ferrite-server:"))]
    check(not flagged, f"no flagged log lines {flagged}")
    if args.verbose:
        for line in run1_log + ["----"] + ferrite.log:
            print("  | " + line)
    shutil.rmtree(work, ignore_errors=True)
    print("RESULT:", "ok" if not failures else "differences")
    return 0 if not failures else 1


def bulk_blocks(payload):
    """{(x, y, z): (id, meta)} of every block in a Map Chunk Bulk."""
    import zlib
    count, length = struct.unpack(">hi", payload[:6])
    data = zlib.decompress(payload[7:7 + length])
    blocks, offset = {}, 0
    for i in range(count):
        cx, cz, primary, add = struct.unpack(">iiHH", payload[7 + length + 12 * i:19 + length + 12 * i])
        sections = [y for y in range(16) if primary >> y & 1]
        n = len(sections)
        for k, sy in enumerate(sections):
            ids = data[offset + 4096 * k:offset + 4096 * (k + 1)]
            metas = data[offset + 4096 * n + 2048 * k:offset + 4096 * n + 2048 * (k + 1)]
            for j in range(4096):
                blocks[(cx * 16 + j % 16, sy * 16 + j // 256, cz * 16 + j // 16 % 16)] = (
                    ids[j], metas[j // 2] >> 4 * (j % 2) & 15)
        offset += n * (4096 + 3 * 2048) + bin(add).count("1") * 2048 + 256
    return blocks


def observe(args):
    sys.stdout.reconfigure(encoding="utf-8")
    known = json.loads(args.state.read_text()) if args.state.exists() else []
    # Positions from earlier runs: their blocks are read from the chunks.
    earlier = [tuple(at) for at in known]
    bot = d09.Client(args.port, args.name, watch=(S2C_BLOCK_CHANGE, S2C_MULTI_BLOCK_CHANGE, 0x26))
    bot.echo(bot.wait_teleport(1), on_ground=True)
    print(f"{args.name} at {bot.teleports[0][1]}", flush=True)
    from_chunks, bulks, printed, reported = {}, 0, 0, False
    try:
        while bot.disconnect is None:
            time.sleep(0.2)
            frames = [f for f in list(bot.frames) if f[1] == 0x26]
            for _, _, payload in frames[bulks:]:
                from_chunks.update(bulk_blocks(payload))
            bulks = len(frames)
            changes = observed(bot, 0)
            for at, block in changes[printed:]:
                print(f"block change {at} -> {block}", flush=True)
                if list(at) not in known:
                    known.append(list(at))
            printed = len(changes)
            if not reported and earlier and all(at in from_chunks for at in earlier):
                reported = True
                for at in earlier:
                    print(f"from the chunks: {at} is {from_chunks[at]}", flush=True)
            args.state.write_text(json.dumps(known))
    except KeyboardInterrupt:
        pass
    print(f"disconnected: {bot.disconnect}")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    rec = commands.add_parser("record", help="record a vanilla client changing blocks")
    rec.add_argument("--stand", type=Path, required=True, help="ferrite-reference directory")
    rec.add_argument("--level", default="d10")
    rec.add_argument("--upstream", type=int, default=25569)
    rec.add_argument("--listen", type=int, default=25579)
    rec.add_argument("--name", default="FerriteDev")
    rec.add_argument("--out", type=Path, required=True, help="trace JSON")
    rep = commands.add_parser("replay", help="replay the trace to Ferrite and compare")
    rep.add_argument("--trace", type=Path, required=True)
    rep.add_argument("--ferrite", type=Path, default=Path("target/release/ferrite-server.exe"))
    rep.add_argument("--speed", type=float, default=1.0)
    rep.add_argument("--verbose", action="store_true")
    obs = commands.add_parser("observe", help="second client for the manual check")
    obs.add_argument("--port", type=int, default=25565)
    obs.add_argument("--name", default="Observer")
    obs.add_argument("--state", type=Path, required=True, help="JSON of positions seen changing")
    args = parser.parse_args()
    return {"record": record, "replay": replay, "observe": observe}[args.command](args)


if __name__ == "__main__":
    sys.exit(main())
