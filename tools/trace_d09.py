"""D09 movement traces: record a vanilla 1.7.10 client on the S09 stand.

``record`` prepares a fresh S09 world (flat, seed 909) on the vanilla
dedicated server, puts a logging proxy in front of it and walks the player
through the S09 movement experiments with chat instructions and console
commands: walking into a block, jumping onto it, falls from 3, 4 and 8
blocks, and a walk across chunk borders. Every packet in both directions,
every console command and the health updates are written to a JSON trace,
which ``replay`` sends to another server.

``replay`` runs Ferrite on a copy of the recorded world and plays the
client's movement packets back with their original timing. Console ``tp``
commands are repeated on Ferrite's console. The result lists every position
correction beyond the teleports, the falls Ferrite logged and the columns it
unloaded, next to what vanilla did.

Only the standard library is used.
"""
import argparse
import asyncio
import json
import shutil
import socket
import struct
import subprocess
import tempfile
import sys
import threading
import time
from pathlib import Path

C2S_PLAYER, C2S_POSITION, C2S_LOOK, C2S_POSITION_LOOK = 0x03, 0x04, 0x05, 0x06
S2C_HEALTH, S2C_POSITION = 0x06, 0x08
S2C_CHUNK_DATA, S2C_DISCONNECT = 0x21, 0x40
MOVEMENT_IDS = (C2S_PLAYER, C2S_POSITION, C2S_LOOK, C2S_POSITION_LOOK)

S09_PROPERTIES = """server-ip=127.0.0.1
server-port={port}
online-mode=false
level-name={level}
level-type=FLAT
level-seed=909
generate-structures=false
spawn-animals=false
spawn-monsters=false
spawn-npcs=false
gamemode=0
difficulty=1
enable-command-block=true
view-distance=3
motd=Ferrite D09 S09 reference
"""

WALL = (467, 4, -551)
START = (465.5, 4.0, -550.5)
WALK_START = (465.5, 4.0, -540.5)
FALLS = (3, 4, 8)


def read_varint(data, offset):
    value = shift = 0
    while True:
        if offset >= len(data):
            return None, offset
        byte = data[offset]
        offset += 1
        value |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return value, offset
        shift += 7
        if shift > 35:
            raise ValueError("VarInt too long")


def split_frames(buffer):
    """Yields (packet id, payload) for complete frames and returns the rest."""
    frames = []
    while True:
        length, start = read_varint(buffer, 0)
        if length is None or len(buffer) < start + length:
            return frames, buffer
        body = buffer[start:start + length]
        buffer = buffer[start + length:]
        packet_id, payload_start = read_varint(body, 0)
        frames.append((packet_id, body[payload_start:]))


def decode_c2s(packet_id, payload):
    """Movement fields of C→S Player packets (protocol 5)."""
    if packet_id == C2S_PLAYER:
        return {"on_ground": payload[0] != 0}
    if packet_id == C2S_POSITION:
        x, y, stance, z = struct.unpack(">dddd", payload[:32])
        return {"x": x, "y": y, "stance": stance, "z": z, "on_ground": payload[32] != 0}
    if packet_id == C2S_LOOK:
        yaw, pitch = struct.unpack(">ff", payload[:8])
        return {"yaw": yaw, "pitch": pitch, "on_ground": payload[8] != 0}
    if packet_id == C2S_POSITION_LOOK:
        x, y, stance, z, yaw, pitch = struct.unpack(">ddddff", payload[:40])
        return {"x": x, "y": y, "stance": stance, "z": z, "yaw": yaw, "pitch": pitch,
                "on_ground": payload[40] != 0}
    return None


def decode_s2c(packet_id, payload):
    if packet_id == S2C_POSITION:
        x, y, z, yaw, pitch = struct.unpack(">dddff", payload[:32])
        return {"x": x, "eyes_y": y, "z": z, "yaw": yaw, "pitch": pitch, "on_ground": payload[32] != 0}
    if packet_id == S2C_HEALTH:
        health, = struct.unpack(">f", payload[:4])
        return {"health": health}
    return None


class Trace:
    """Events in arrival order; the live player state for the driver."""

    def __init__(self):
        self.started = time.monotonic()
        self.events = []
        self.lock = threading.Lock()
        self.position = None
        self.on_ground = False
        self.health = None
        self.connected = False
        self.last_move = time.monotonic()

    def now(self):
        return round(time.monotonic() - self.started, 4)

    def add(self, kind, **fields):
        with self.lock:
            self.events.append({"t": self.now(), "kind": kind, **fields})

    def packet(self, direction, packet_id, payload):
        decoded = (decode_c2s if direction == "c2s" else decode_s2c)(packet_id, payload)
        event = {"dir": direction, "id": packet_id, "data": payload.hex()}
        if decoded is not None:
            event["decoded"] = decoded
        self.add("packet", **event)
        if direction == "c2s" and decoded is not None:
            if "x" in decoded:
                new = (decoded["x"], decoded["y"], decoded["z"])
                if self.position is None or max(abs(a - b) for a, b in zip(new, self.position)) > 1e-4:
                    self.last_move = time.monotonic()
                self.position = new
            self.on_ground = decoded["on_ground"]
        if direction == "s2c" and decoded is not None and "health" in decoded:
            self.health = decoded["health"]

    def still_for(self, seconds):
        return time.monotonic() - self.last_move >= seconds


async def proxy(trace, listen, upstream):
    async def handle(client_reader, client_writer):
        server_reader, server_writer = await asyncio.open_connection("127.0.0.1", upstream)
        trace.connected = True
        trace.add("connect")

        async def pump(reader, writer, direction):
            buffer = b""
            try:
                while True:
                    chunk = await reader.read(65536)
                    if not chunk:
                        break
                    writer.write(chunk)
                    await writer.drain()
                    buffer += chunk
                    frames, buffer = split_frames(buffer)
                    for packet_id, payload in frames:
                        trace.packet(direction, packet_id, payload)
            except (ConnectionError, OSError):
                pass
            finally:
                writer.close()

        await asyncio.gather(pump(client_reader, server_writer, "c2s"),
                             pump(server_reader, client_writer, "s2c"))
        trace.connected = False
        trace.add("disconnect")

    server = await asyncio.start_server(handle, "127.0.0.1", listen)
    async with server:
        await server.serve_forever()


class Vanilla:
    def __init__(self, stand, server_dir, trace):
        self.trace = trace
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

    def wait_log(self, needle, timeout=300):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for line in self.log:
                if needle in line:
                    return line
            time.sleep(0.1)
        raise TimeoutError(f"vanilla did not log {needle!r}")

    def wait_log_after(self, needle, start, timeout=120):
        """Like wait_log, for lines logged after index `start`."""
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            for line in self.log[start:]:
                if needle in line:
                    return line
            time.sleep(0.1)
        raise TimeoutError(f"vanilla did not log {needle!r}")

    def command(self, line):
        self.trace.add("console", command=line)
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()


def wait_until(condition, timeout=600, poll=0.05):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if condition():
            return True
        time.sleep(poll)
    raise TimeoutError("step did not finish in time")


def record(args):
    # Console output carries the Russian chat prompts.
    sys.stdout.reconfigure(encoding="utf-8")
    stand = args.stand
    server_dir = stand / "server-s09"
    server_dir.mkdir(exist_ok=True)
    for name in ("minecraft_server.1.7.10.jar", "log4j2_17-111.xml", "eula.txt"):
        shutil.copy2(stand / "server-s06" / name, server_dir / name)
    shutil.rmtree(server_dir / args.level, ignore_errors=True)
    (server_dir / "server.properties").write_text(
        S09_PROPERTIES.format(port=args.upstream, level=args.level), encoding="ascii")

    trace = Trace()
    vanilla = Vanilla(stand, server_dir, trace)
    vanilla.wait_log("Done (")
    vanilla.command("gamerule naturalRegeneration false")
    vanilla.command("setblock {} {} {} minecraft:stone".format(*WALL))

    loop = asyncio.new_event_loop()
    threading.Thread(target=lambda: loop.run_until_complete(
        proxy(trace, args.listen, args.upstream)), daemon=True).start()
    print(f"Join '127.0.0.1:{args.listen}' in the client as {args.name}.", flush=True)
    vanilla.wait_log(f"{args.name} joined the game", timeout=1800)
    player = args.name

    def say(text):
        vanilla.command(f"say {text}")
        print("  >", text, flush=True)

    def step(title):
        trace.add("step", title=title)
        print(title, flush=True)

    time.sleep(3)
    vanilla.command(f"gamemode 0 {player}")
    step("wall")
    vanilla.command("tp {} {} {} {}".format(player, *START))
    say("Шаг 1 из 4. Повернись к каменному блоку рядом (он на востоке), зажми W и иди в него, пока не упрёшься. Не прыгай.")
    wait_until(lambda: trace.position and trace.position[0] > 466.5 and trace.still_for(1.5))
    step("jump")
    say("Шаг 2 из 4. Запрыгни на блок (W + пробел) и отпусти клавиши.")
    wait_until(lambda: trace.position and abs(trace.position[1] - 5.0) < 1e-6
               and trace.on_ground and trace.still_for(1.5))

    say("Шаг 3 из 4. Падения: просто стой и ничего не нажимай.")
    for height in FALLS:
        step(f"fall {height}")
        vanilla.command(f"effect {player} 6 1 4")
        time.sleep(2)
        support = (465, 3 + height, -551)
        vanilla.command("setblock {} {} {} minecraft:stone".format(*support))
        vanilla.command(f"tp {player} 465.5 {4 + height} -550.5")
        time.sleep(0.5)
        wait_until(lambda: trace.position and abs(trace.position[1] - (4 + height)) < 1e-6
                   and trace.on_ground and trace.still_for(1.0))
        before = trace.health
        vanilla.command("setblock {} {} {} minecraft:air".format(*support))
        wait_until(lambda: trace.position and abs(trace.position[1] - 4.0) < 1e-6
                   and trace.on_ground and trace.still_for(1.0))
        time.sleep(1)
        trace.add("fall", height=height, health_before=before, health_after=trace.health)
        print(f"  fall {height}: health {before} -> {trace.health}", flush=True)

    step("walk")
    vanilla.command(f"effect {player} 6 1 4")
    vanilla.command("tp {} {} {} {}".format(player, *WALK_START))
    time.sleep(1)
    say("Шаг 4 из 4. Повернись на восток (F3: facing east), зажми W и иди прямо, примерно 50 блоков. Я скажу, когда хватит.")
    wait_until(lambda: trace.position and trace.position[0] > WALK_START[0] + 50)
    say("Хватит, отпусти W.")
    wait_until(lambda: trace.still_for(1.5))
    step("done")
    say("Готово, спасибо! Можно отключаться (Esc - Disconnect).")
    wait_until(lambda: not trace.connected, timeout=600)
    vanilla.command("stop")
    vanilla.proc.wait(60)
    # The world as the session left it (wall in place, supports removed, the
    # walk's chunks generated) is what a replay runs on.
    world_copy = args.out.with_suffix(".world")
    shutil.rmtree(world_copy, ignore_errors=True)
    shutil.copytree(server_dir / args.level, world_copy)

    args.out.write_text(json.dumps({"name": player, "events": trace.events}), encoding="utf-8")
    falls = [e for e in trace.events if e["kind"] == "fall"]
    print(f"trace: {len(trace.events)} events -> {args.out}")
    for fall in falls:
        print(f"  fall {fall['height']}: {fall['health_before']} -> {fall['health_after']}")


def varint(value):
    out = bytearray()
    while True:
        byte = value & 0x7F
        value >>= 7
        if value:
            out.append(byte | 0x80)
        else:
            out.append(byte)
            return bytes(out)


def frame(packet_id, payload):
    body = varint(packet_id) + payload
    return varint(len(body)) + body


def string(text):
    data = text.encode("utf-8")
    return varint(len(data)) + data


def unloaded_column(payload):
    """(x, z) of a Chunk Data packet that unloads a column, else None."""
    x, z, ground_up, primary = struct.unpack(">iiBH", payload[:11])
    return (x, z) if ground_up and primary == 0 else None


class Ferrite:
    """Ferrite on a copy of the recorded world, console on stdin."""

    def __init__(self, binary, world, extra):
        self.log = []
        self.proc = subprocess.Popen(
            [str(binary), "--world-dir", str(world), "--port", "0", *extra],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            text=True, encoding="utf-8", errors="replace")
        self.port = None
        for line in self.proc.stdout:
            self.log.append(line.rstrip())
            if line.startswith("Listening on "):
                self.port = int(line.rsplit(":", 1)[1])
                break
        threading.Thread(target=self._pump, daemon=True).start()

    def _pump(self):
        for line in self.proc.stdout:
            self.log.append(line.rstrip())

    def command(self, line):
        self.proc.stdin.write(line + "\n")
        self.proc.stdin.flush()

    def stop(self):
        try:
            self.command("stop")
            self.proc.wait(10)
        except (OSError, subprocess.TimeoutExpired):
            self.proc.kill()


class Client:
    """A protocol-5 connection that records what the server sends."""

    def __init__(self, port, name, watch=()):
        self.sock = socket.create_connection(("127.0.0.1", port))
        self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        self.lock = threading.Lock()
        self.started = time.monotonic()
        self.teleports = []  # (time, (x, feet y, z))
        self.unloads = []
        self.disconnect = None
        # Play packets with these IDs are kept as (time, id, payload).
        self.watch = set(watch)
        self.frames = []
        handshake = varint(5) + string("127.0.0.1") + struct.pack(">H", port) + varint(2)
        self.send(frame(0x00, handshake) + frame(0x00, string(name)))
        threading.Thread(target=self._read, daemon=True).start()

    def send(self, data):
        with self.lock:
            self.sock.sendall(data)

    def _read(self):
        buffer = b""
        state = "login"
        while True:
            try:
                chunk = self.sock.recv(65536)
            except OSError:
                return
            if not chunk:
                return
            buffer += chunk
            frames, buffer = split_frames(buffer)
            for packet_id, payload in frames:
                if state == "login":
                    if packet_id == 0x02:
                        state = "play"
                    continue
                now = time.monotonic() - self.started
                if packet_id in self.watch:
                    self.frames.append((now, packet_id, payload))
                if packet_id == 0x00:
                    self.send(frame(0x00, payload))
                elif packet_id == S2C_POSITION:
                    d = decode_s2c(packet_id, payload)
                    eyes = struct.unpack(">f", struct.pack(">f", 1.62))[0]
                    self.teleports.append((now, (d["x"], d["eyes_y"] - eyes, d["z"])))
                elif packet_id == S2C_CHUNK_DATA:
                    column = unloaded_column(payload)
                    if column:
                        self.unloads.append(column)
                elif packet_id == S2C_DISCONNECT:
                    self.disconnect = payload[1:].decode("utf-8", "replace")

    def wait_teleport(self, count, timeout=10):
        wait_until(lambda: len(self.teleports) >= count, timeout=timeout, poll=0.01)
        return self.teleports[count - 1][1]

    def echo(self, at, on_ground=False):
        x, y, z = at
        payload = struct.pack(">ddddff?", x, y, y + 1.62, z, 0.0, 0.0, on_ground)
        self.send(frame(C2S_POSITION_LOOK, payload))


def replay(args):
    sys.stdout.reconfigure(encoding="utf-8")
    recorded = json.loads(args.trace.read_text(encoding="utf-8"))
    name = recorded["name"]
    events = recorded["events"]
    # The session that played: from the last connect on.
    start = max(i for i, e in enumerate(events) if e["kind"] == "connect")
    session = events[start:]
    first_position = next(e["decoded"] for e in session
                          if e["kind"] == "packet" and e["dir"] == "s2c" and e["id"] == S2C_POSITION)
    vanilla_unloads = [unloaded_column(bytes.fromhex(e["data"])) for e in session
                       if e["kind"] == "packet" and e["dir"] == "s2c" and e["id"] == S2C_CHUNK_DATA]
    vanilla_unloads = [c for c in vanilla_unloads if c]

    work = Path(tempfile.mkdtemp(prefix="ferrite-d09-replay-"))
    world = work / "world"
    shutil.copytree(args.trace.with_suffix(".world"), world)
    ferrite = Ferrite(args.ferrite, world, ["--view-distance", "3", "--gamemode", "0"])
    try:
        client = Client(ferrite.port, name)
        # Ferrite spawns the player at its own random spot: confirm it, then
        # move to where vanilla put the player.
        client.echo(client.wait_teleport(1))
        time.sleep(1.0)
        x, z = first_position["x"], first_position["z"]
        y = first_position["eyes_y"] - struct.unpack(">f", struct.pack(">f", 1.62))[0]
        # First far away: a short hop from the random spawn would not move
        # the view centre (it moves after 8 blocks) and the unloads during
        # the walk would differ from vanilla's for that reason alone.
        ferrite.command(f"tp {name} {x + 200!r} {y!r} {z!r}")
        client.echo(client.wait_teleport(2))
        time.sleep(0.5)
        ferrite.command(f"tp {name} {x!r} {y!r} {z!r}")
        client.echo(client.wait_teleport(3))
        time.sleep(1.0)
        expected = 3
        # Unloads of the move from Ferrite's spawn are not part of the trace.
        setup_unloads = len(client.unloads)

        t0 = session[0]["t"]
        began = time.monotonic()
        paused = 0.0
        for event in session:
            due = began + paused + (event["t"] - t0) / args.speed
            delay = due - time.monotonic()
            if delay > 0:
                time.sleep(delay)
            if event["kind"] == "console" and event["command"].startswith("tp "):
                waited = time.monotonic()
                ferrite.command(event["command"])
                expected += 1
                client.wait_teleport(expected)
                paused += time.monotonic() - waited
            elif event["kind"] == "packet" and event["dir"] == "c2s" and event["id"] in MOVEMENT_IDS:
                client.send(frame(event["id"], bytes.fromhex(event["data"])))
            elif event["kind"] == "step":
                print(f"step: {event['title']}", flush=True)
            if client.disconnect:
                break
        time.sleep(2)
        kicked = client.disconnect
    finally:
        ferrite.stop()
    unloads = client.unloads[setup_unloads:]

    corrections = client.teleports[expected:]
    falls = [line for line in ferrite.log if f"{name} fell" in line]
    flagged = [line for line in ferrite.log
               if any(word in line for word in ("moved wrongly", "moved too quickly", "held at", "kicked"))]
    print(f"teleports: {len(client.teleports)} ({expected} expected from tp)")
    for when, at in corrections:
        print(f"  extra correction at {when:.2f}s to {at}")
    print("falls:")
    for line in falls:
        print("  " + line.split("] ")[-1])
    for line in flagged:
        print("  flagged: " + line)
    if kicked:
        print(f"kicked: {kicked}")
    print(f"unloads: ferrite {len(unloads)}, vanilla {len(vanilla_unloads)}")
    print(f"  only ferrite: {sorted(set(unloads) - set(vanilla_unloads))}")
    print(f"  only vanilla: {sorted(set(vanilla_unloads) - set(unloads))}")
    if args.verbose:
        print("spawn:", client.teleports[0][1])
        print("setup unloads:", client.unloads[:setup_unloads])
        print("unloads:", unloads)
        for line in ferrite.log:
            print("  | " + line)
    shutil.rmtree(work, ignore_errors=True)
    same_unloads = sorted(unloads) == sorted(vanilla_unloads)
    ok = not corrections and not flagged and not kicked and same_unloads
    print("RESULT:", "ok" if ok else "differences")
    return 0 if ok else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    rec = commands.add_parser("record", help="record a vanilla client on the S09 stand")
    rec.add_argument("--stand", type=Path, required=True, help="ferrite-reference directory")
    rec.add_argument("--level", default="s09-d09")
    rec.add_argument("--upstream", type=int, default=25569)
    rec.add_argument("--listen", type=int, default=25579)
    rec.add_argument("--name", default="FerriteDev")
    rec.add_argument("--out", type=Path, required=True, help="trace JSON")
    rep = commands.add_parser("replay", help="replay a trace against Ferrite")
    rep.add_argument("--trace", type=Path, required=True, help="trace JSON from record")
    rep.add_argument("--ferrite", type=Path, required=True, help="ferrite-server binary")
    rep.add_argument("--speed", type=float, default=1.0)
    rep.add_argument("--verbose", action="store_true", help="print Ferrite's log and every unload")
    args = parser.parse_args()
    if args.command == "record":
        return record(args)
    return replay(args)


if __name__ == "__main__":
    sys.exit(main())
