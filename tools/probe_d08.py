"""D08: capture spawn positions and chunk columns from a protocol-5 server, or
compare two such captures (vanilla 1.7.10 against Ferrite Worlds).

capture: log in --logins times with fresh offline names, answer Keep Alive,
record the Position And Look and the SHA-256 of every column received in
Map Chunk Bulk within --seconds. Standard library only.

compare: match spawn columns and chunk columns of two capture reports.
"""

import argparse
import contextlib
import hashlib
import io
import json
from pathlib import Path
import socket
import sys
import time

if __package__:
    from . import probe_s04 as wire
    from . import probe_s07 as s07
else:
    import probe_s04 as wire
    import probe_s07 as s07

HOST = "127.0.0.1"
KEEP_ALIVE, JOIN_GAME, SPAWN_POSITION, POSITION, MAP_CHUNK_BULK, DISCONNECT = (
    0x00, 0x01, 0x05, 0x08, 0x26, 0x40)


def bulk_columns(body):
    """Like probe_s07.read_bulk, but also returns each column's raw bytes."""
    count, compressed_size, sky = s07.read_fields(body, ">hiB")
    compressed = wire.exact(body, compressed_size)
    columns = [s07.COLUMN.unpack(wire.exact(body, s07.COLUMN.size)) for _ in range(count)]
    wire.finish(body)
    sizes = [s07.column_size(primary, add, sky, True) for _, _, primary, add in columns]
    data = s07.inflate_chunk(compressed, sum(sizes))
    offset = 0
    for (x, z, primary, add), size in zip(columns, sizes):
        yield x, z, primary, add, bool(sky), data[offset:offset + size]
        offset += size


def array_diff(primary, add, sky, a, b):
    """Which arrays of two raw columns with the same bitmaps differ, and how many bytes."""
    n = primary.bit_count()
    parts = [("blocks", 4096 * n), ("metadata", 2048 * n), ("block_light", 2048 * n)]
    if sky:
        parts.append(("sky_light", 2048 * n))
    parts += [("add", 2048 * add.bit_count()), ("biomes", 256)]
    out, offset = {}, 0
    for name, size in parts:
        diff = sum(x != y for x, y in zip(a[offset:offset + size], b[offset:offset + size]))
        if diff:
            out[name] = diff
        offset += size
    return out


def login_session(port, name, seconds, dump=None):
    with socket.create_connection((HOST, port), timeout=s07.TIMEOUT) as sock:
        with sock.makefile("rb") as stream:
            wire.send(sock, 0, wire.handshake(HOST, port, 2))
            wire.send(sock, 0, wire.string(name))
            packet_id, body = wire.receive(stream)
            wire.check(packet_id == 0x02, "Expected Login Success")
            session = dict(name=name, join_game=None, spawn_point=None, position=None,
                           columns={}, bulk_packets=0, first_bulk_ms=None)
            start = time.monotonic()
            deadline = start + seconds
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    break
                sock.settimeout(remaining)
                try:
                    packet_id, body = wire.receive(stream)
                except (TimeoutError, socket.timeout):
                    break
                if packet_id == KEEP_ALIVE:
                    token = wire.exact(body, 4)
                    wire.send(sock, 0, token)
                elif packet_id == JOIN_GAME and session["join_game"] is None:
                    session["join_game"] = wire.join_game(body)
                elif packet_id == SPAWN_POSITION and session["spawn_point"] is None:
                    session["spawn_point"] = list(s07.read_fields(body, ">iii"))
                elif packet_id == POSITION and session["position"] is None:
                    session["position"] = s07.read_position(body)
                elif packet_id == MAP_CHUNK_BULK:
                    session["bulk_packets"] += 1
                    if session["first_bulk_ms"] is None:
                        session["first_bulk_ms"] = round((time.monotonic() - start) * 1000)
                    for x, z, primary, add, sky, raw in bulk_columns(body):
                        key = f"{x},{z}"
                        session["columns"][key] = dict(
                            primary_bitmap=primary, add_bitmap=add, sky_light=sky,
                            sha256=hashlib.sha256(raw).hexdigest())
                        if dump is not None:
                            (dump / f"{x}_{z}.bin").write_bytes(raw)
                elif packet_id == DISCONNECT:
                    raise ValueError("Disconnected: " + wire.read_string(body))
            return session


def capture(args):
    report = dict(port=args.port, sessions=[])
    for index in range(args.logins):
        name = f"{args.prefix}{index:02d}"[:16]
        # probe_s04 prints every packet; keep only the per-session summary.
        dump = None
        if args.dump_dir is not None:
            dump = args.dump_dir / name
            dump.mkdir(parents=True, exist_ok=True)
        with contextlib.redirect_stdout(io.StringIO()):
            session = login_session(args.port, name, args.seconds, dump)
        report["sessions"].append(session)
        p = session["position"]
        print(f"{name}: spawn ({p['x']}, {p['y'] - 1.62:.2f}, {p['z']}) columns="
              f"{len(session['columns'])} bulks={session['bulk_packets']}", flush=True)
    with args.report.open("x", encoding="utf-8") as output:
        json.dump(report, output, indent=1)
        output.write("\n")


def feet_y(position):
    # S→C Position And Look carries the eye height (feet + 1.62 as a float).
    return round(position["y"] - float.fromhex("0x1.9eb852p+0"), 6)


def compare(args):
    a, b = (json.loads(path.read_text(encoding="utf-8")) for path in (args.a, args.b))
    columns_a, columns_b = {}, {}
    for report, columns in ((a, columns_a), (b, columns_b)):
        for session in report["sessions"]:
            for key, column in session["columns"].items():
                columns.setdefault(key, set()).add(column["sha256"])
    shared = sorted(set(columns_a) & set(columns_b))
    differ = [key for key in shared if columns_a[key] != columns_b[key]]
    print(f"columns: A={len(columns_a)} B={len(columns_b)} shared={len(shared)} "
          f"identical={len(shared) - len(differ)} different={len(differ)}")
    for key in differ[:args.show]:
        print(f"  differ {key}: A={sorted(columns_a[key])} B={sorted(columns_b[key])}")
    unstable = [key for key, shas in {**columns_a, **columns_b}.items() if len(shas) > 1]
    if unstable:
        print(f"  columns with more than one SHA within one report: {len(unstable)}")
    for label, report in (("A", a), ("B", b)):
        joins = {json.dumps(s["join_game"], sort_keys=True) for s in report["sessions"]}
        spawns = {tuple(s["spawn_point"] or ()) for s in report["sessions"]}
        print(f"{label}: join_game={sorted(joins)} spawn_point={sorted(spawns)}")
    return 0 if not differ else 1


def diff(args):
    """Per differing column: which arrays differ; then totals per array kind."""
    report = json.loads(args.report.read_text(encoding="utf-8"))
    meta = {}
    for session in report["sessions"]:
        meta.update(session["columns"])
    totals, same, layout = {}, 0, 0
    for path_a in sorted(args.a.glob("*.bin")):
        path_b = args.b / path_a.name
        if not path_b.exists():
            continue
        a, b = path_a.read_bytes(), path_b.read_bytes()
        if a == b:
            same += 1
            continue
        key = path_a.stem.replace("_", ",")
        column = meta[key]
        if len(a) != len(b):
            layout += 1
            print(f"{key}: different layout ({len(a)} vs {len(b)} bytes)")
            continue
        arrays = array_diff(column["primary_bitmap"], column["add_bitmap"],
                            column.get("sky_light", True), a, b)
        print(f"{key}: {arrays}")
        for name in arrays:
            totals[name] = totals.get(name, 0) + 1
    print(f"identical columns: {same}; different layout: {layout}; "
          f"columns differing per array: {totals}")
    return 0


def spawns(args):
    """Print one "x y z" feet position per session, for tests/d08_reference.rs."""
    report = json.loads(args.report.read_text(encoding="utf-8"))
    for session in report["sessions"]:
        p = session["position"]
        print(f"{p['x']} {feet_y(p):g} {p['z']}")
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    spw = commands.add_parser("spawns")
    spw.add_argument("report", type=Path)
    cap = commands.add_parser("capture")
    cap.add_argument("--port", type=int, required=True)
    cap.add_argument("--logins", type=int, default=1)
    cap.add_argument("--seconds", type=float, default=6.0)
    cap.add_argument("--prefix", default="D08Probe")
    cap.add_argument("--report", type=Path, required=True)
    cap.add_argument("--dump-dir", type=Path,
                     help="also write each column's raw bytes to DIR/<name>/<x>_<z>.bin")
    dif = commands.add_parser("diff", help="compare raw column dumps array by array")
    dif.add_argument("a", type=Path, help="dump directory of one session")
    dif.add_argument("b", type=Path, help="dump directory of another session")
    dif.add_argument("report", type=Path, help="capture report of A (for the bitmaps)")
    cmp_ = commands.add_parser("compare")
    cmp_.add_argument("a", type=Path)
    cmp_.add_argument("b", type=Path)
    cmp_.add_argument("--show", type=int, default=10)
    args = parser.parse_args()
    try:
        if args.command == "capture":
            capture(args)
            return 0
        if args.command == "spawns":
            return spawns(args)
        if args.command == "diff":
            return diff(args)
        return compare(args)
    except (OSError, EOFError, ValueError, LookupError, TypeError) as exc:
        parser.exit(1, f"FAIL: {exc}\n")


if __name__ == "__main__":
    sys.exit(main())
