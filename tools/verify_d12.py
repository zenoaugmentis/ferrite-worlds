"""Run D12 comparisons against a local, unmodified vanilla 1.7.10 server jar."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile
import shutil

ROOT = Path(__file__).resolve().parents[1]
SHA1 = "952438ac4e01b4d115c5fc38f891710c4941df29"
# Mode, seed, origin, square side, structures.
JUNGLE = [(1, 46, 3), (1, 55, -22), (1, 82, -18), (12345, 72, -155), (-42, -272, 9)]
VILLAGES = [(12345, 81, -79), (1, -81, -90), (-42, 15, -30), (9223372036854775807, 13, 12)]
CASES = [
    *(("isolated", seed, x, z, 1, enabled)
      for seed, x, z in VILLAGES + [(12345, 81, -81), (1, -80, -91)] for enabled in (False, True)),
    *(("village", seed, x - 2, z - 2, 5, True) for seed, x, z in VILLAGES),
    *(("jungle", seed, x, z, 1, True) for seed, x, z in JUNGLE),
    *(("isolated", seed, x, z, 1, enabled)
      for seed, x, z in JUNGLE for enabled in (False, True)),
    *(("pyramid", seed, x, z, 2, True)
      for seed, x, z in [(12345, -74, -75), (12345, 86, -14), (12345, 87, -75),
                         (-42, -14, -41), (-42, -13, -30), (-42, 13, -79), (12345, -376, 2)]),
    *(("isolated", 12345, x, z, 1, enabled)
      for x, z in [(-74, -75), (22, -4), (23, -4), (-88, -3), (-96, -65), (-5, -77)] for enabled in (False, True)),
    ("mine", 12345, 21, -5, 4, True),
    ("mine", 12345, 20, -7, 5, True),
    ("raw", 12345, 0, 0, 2, True),
    # Cross both zero axes on eight additional seeds, including signed limits.
    *(("raw", seed, -1, -1, 2, True)
      for seed in [-(1 << 63), -42, 0, 1, 42, 777, 98765, (1 << 63) - 1]),
    ("isolated", -(1 << 63), -1, -1, 1, False),
    ("pop", 12345, -2, -2, 4, False),
    *(("pop", seed, 0, 0, side, enabled)
      for seed, side in [(1, 4), (12345, 6)] for enabled in (False, True)),
    ("isolated", 12345, 0, 0, 1, False),
    ("isolated", 12345, -2, -3, 1, False),
    ("isolated", 1, 0, 0, 1, False),
    ("isolated", 42, 3, -2, 1, False),
    ("isolated", 12345, -26, 49, 1, False),
    ("isolated", 12345, -26, 49, 1, True),
    ("isolated", 12345, 49, -18, 1, False),
    ("isolated", 12345, 49, -18, 1, True),
    *(("isolated", 12345, x, z, 1, enabled)
      for x, z in [(-46, 59), (-44, 59)] for enabled in (False, True)),
    ("isolated", 12345, -24, 26, 1, False),
    # Swamp canopy overlap, a second swamp, and mutation samples from biomeSamples.
    ("isolated", 98765, 26, 38, 1, False),
    # Structure lost by the experimental combined window along Z.
    *(("isolated", 42, 182, -103, 1, enabled) for enabled in (False, True)),
    ("isolated", 777, 2, -8, 1, False),
    ("isolated", 777, -42, -126, 1, False),
    ("isolated", 98765, -4, -54, 1, False),
    *(("isolated", 12345, x, z, 1, False)
      for x, z in [(36, 16), (37, 16), (36, 17), (98, 58), (37, 17), (38, 17), (39, 16), (39, 18)]),
    ("isolated", 12345, 0, 58, 1, False),
    ("isolated", 12345, -4, 54, 1, False),
    ("isolated", 12345, 1, 58, 1, False),
    ("isolated", 12345, -1, 58, 1, False),
    ("isolated", 12345, -24, 30, 1, False),
    ("isolated", 12345, -66, -10, 1, False),
    ("isolated", 12345, 58, -46, 1, False),
    ("isolated", 12345, 2, -8, 1, False),
    ("isolated", 12345, -8, -4, 1, False),
    ("isolated", 12345, 42, 10, 1, False),
    ("isolated", 12345, 14, -2, 1, False),
    *(("isolated", seed, x, z, 1, False)
      for seed, x, z in [(1, -182, 94), (1, -182, 90), (0, -140, -16), (42, 0, 0),
                         (1, -90, 4), (1, -116, 16), (-42, -58, 66), (-42, -59, 66),
                         (42, 182, -104)]),
    *(("isolated", seed, x, z, 1, False)
      for seed, x, z in [(0, -14, -6), (0, -24, -10), (0, -14, -10), (0, -28, -114),
                         (0, 84, -96), (0, 76, -86), (-42, 72, -66), (-42, 62, -92),
                         (-42, 46, -92), (1, -180, 140)]),
]
TESTS = {"village": "structures::village::works::tests::matches_village_works",
         "jungle": "structures::temple_tests::matches_jungle",
         "pyramid": "structures::temple_tests::matches_pyramid",
         "mine": "structures::mine::tests::matches_mine_blocks",
         "raw": "tests::matches_oracle_raw",
         "pop": "populate::tests::matches_oracle_population",
         "isolated": "populate::tests::matches_isolated_oracle_population"}


def verify_rooms(java, work, mode, cases):
    """Compare Java stronghold room placement against the Rust implementation.
    For each (seed, cx, cz) the Java oracle dumps a 7x7 chunk region centred on
    the room chunk into a ``.bin`` file, then the Rust test replays the same
    region and must match it.
    """
    test = f"stronghold_{mode}_java"
    for seed, cx, cz in cases:
        path = work / f"{mode}-{seed}-{cx}-{cz}.bin"
        subprocess.run([*java, mode, str(seed), str(cx - 3), str(cz - 3), "7", "7", "1", str(path)],
                       cwd=work, check=True, timeout=180)
        result = subprocess.run(
            ["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
             test, "--", "--ignored", "--nocapture"],
            cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE,
            env=dict(os.environ, FERRITE_SEED=str(seed), FERRITE_CX=str(cx),
                     FERRITE_CZ=str(cz), FERRITE_PORTAL=str(path)))
        print(result.stdout, flush=True)
        if "1 passed" not in result.stdout:
            raise RuntimeError(f"Missing {mode} comparison for seed {seed} at ({cx}, {cz})")
        print(f"{mode} ok: seed={seed} cx={cx} cz={cz}", flush=True)
def verify_portals(java, work):
    """Compare Java End portal placement against the Rust implementation."""
    verify_rooms(java, work, "portal",
                 [(12345, -44, 59), (12345, -16, -38), (12345, 61, 18), (1, -6, -46)])


def verify_passages(java, work):
    """Compare Java stronghold passage placement against the Rust implementation."""
    verify_rooms(java, work, "passages",
                 [(12345, -44, 59), (12345, -16, -38), (12345, 61, 18), (1, -6, -46)])
def verify_stairs(java, work):
    """Compare Java stronghold stair placement against the Rust implementation."""
    verify_rooms(java, work, "stairs",
                 [(12345, -44, 59), (12345, -16, -38), (12345, 61, 18), (1, -6, -46)])
def verify_stronghold(java, work):
    """Compare Java stronghold placement against the Rust implementation."""
    verify_rooms(java, work, "stronghold",
                 [(12345, -44, 59), (12345, -16, -38), (12345, 61, 18), (1, -6, -46)])


def check_strongholds(dump, fixture):
    """Compare a fresh Java strongholds dump against a compact checked-in fixture.

    The fixture's first line is ``# sha256 HEXDIGEST`` and the remaining lines are
    exactly the 12 ``S ...`` header rows.  The full Java output (headers plus all
    ``P ...`` rows) is hashed and must match the fixture digest, so any missing or
    extra row is rejected without ever regenerating the fixture.
    """
    dump = Path(dump)
    fixture = Path(fixture)
    lines = fixture.read_text(encoding="utf-8").splitlines()
    if not lines or not lines[0].startswith("# sha256 "):
        raise ValueError("Stronghold fixture is missing its '# sha256 HEXDIGEST' header")
    expected_digest = lines[0].split(None, 2)[2]
    fixture_headers = lines[1:]
    if len(fixture_headers) != 12 or any(not line.startswith("S ") for line in fixture_headers):
        raise ValueError("Stronghold fixture must contain exactly 12 'S ...' header rows")
    dump_text = dump.read_text(encoding="utf-8")
    digest = hashlib.sha256(dump_text.encode("utf-8")).hexdigest()
    if digest != expected_digest:
        raise ValueError("Java stronghold layouts differ from the checked-in fixture")
    dump_headers = [line for line in dump_text.splitlines() if line.startswith("S ")]
    if dump_headers != fixture_headers:
        raise ValueError("Java stronghold headers differ from the checked-in fixture")


def verify(jar, work):
    if hashlib.sha1(jar.read_bytes()).hexdigest() != SHA1:
        raise ValueError("Unexpected server jar SHA-1")
    jar = Path(shutil.copyfile(jar, work / "server.jar"))
    subprocess.run(["javac", "--release", "8", "-Xlint:-options", "-encoding", "UTF-8",
                    "-cp", "server.jar", "-d", ".", ROOT / "tools/Oracle1710.java"], cwd=work, check=True)
    java = ["java", f"-Djava.io.tmpdir={work}", "-cp", os.pathsep.join(map(str, (work, jar))), "Oracle1710"]
    animals = subprocess.run([*java, "animals"], cwd=work, check=True, timeout=120,
                             text=True, stdout=subprocess.PIPE)
    fixture = ROOT / "crates/ferrite-server/data/animals-1.7.10.txt"
    if animals.stdout.splitlines() != fixture.read_text(encoding="utf-8").splitlines():
        raise ValueError("Animal spawn fixture differs from Java")
    for test in ("initial_herds_match_java_on_grass", "animal_surfaces_match_java"):
        result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                                 "world::generator::animals::tests::" + test, "--", "--exact"],
                                cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE)
        print(result.stdout, flush=True)
        if "1 passed" not in result.stdout:
            raise RuntimeError(f"Missing animal comparison: {test}")
    rails = subprocess.run([*java, "rails"], cwd=work, check=True, timeout=120,
                           text=True, stdout=subprocess.PIPE)
    fixture = ROOT / "crates/ferrite-server/data/rails-1.7.10.txt"
    if rails.stdout.splitlines() != fixture.read_text(encoding="utf-8").splitlines():
        raise ValueError("Rail junction fixture differs from Java")
    result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                             "world::generator::structures::mine::tests::rail_junctions_match_java_after_every_placement",
                             "--", "--exact"], cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE)
    print(result.stdout, flush=True)
    if "1 passed" not in result.stdout:
        raise RuntimeError("Missing rail junction comparison")
    rooms = subprocess.run([*java, "dungeons"], cwd=work, check=True, timeout=120,
                           text=True, stdout=subprocess.PIPE)
    fixture = ROOT / "crates/ferrite-server/data/dungeons-1.7.10.txt"
    if rooms.stdout.splitlines() != fixture.read_text(encoding="utf-8").splitlines():
        raise ValueError("Dungeon loot or spawner selection differs from the Java fixture")
    result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                             "world::generator::populate::tests::dungeon_spawners_loot_and_next_draw_match_java",
                             "--", "--exact"], cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE)
    print(result.stdout, flush=True)
    if "1 passed" not in result.stdout:
        raise RuntimeError("Missing dungeon comparison")
    starts = work / "starts.txt"
    subprocess.run([*java, "starts", "96", starts, "12345", "1", "-42", "9223372036854775807"],
                   cwd=work, check=True, timeout=120)
    fixture = ROOT / "crates/ferrite-server/data/structure-starts-1.7.10.txt"
    if starts.read_text(encoding="utf-8").splitlines() != fixture.read_text(encoding="utf-8").splitlines():
        raise ValueError("Java structure start predicates differ from the checked-in fixture")
    strongholds = work / "strongholds.txt"
    subprocess.run([*java, "strongholds", "96", strongholds, "12345", "1", "-42", "9223372036854775807"],
                   cwd=work, check=True, timeout=120)
    check_strongholds(strongholds, ROOT / "crates/ferrite-server/data/strongholds-1.7.10.txt")
    verify_portals(java, work)
    verify_passages(java, work)
    verify_stairs(java, work)
    verify_stronghold(java, work)
    result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                             "stronghold_full_java_layouts", "--", "--ignored", "--nocapture"],
                            cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE,
                            env={**os.environ, "FERRITE_STRONGHOLDS": str(strongholds)})
    print(result.stdout, flush=True)
    if "1 passed" not in result.stdout or "12 stronghold starts, 2094 pieces" not in result.stdout:
        raise RuntimeError("Missing stronghold layout comparison")
    fresh = work / "strongholds-radius96.txt"
    subprocess.run([*java, "strongholds", "96", fresh,
                    "0", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13",
                    "14", "15", "16", "17", "18", "19", "20"],
                   cwd=work, check=True, timeout=120)
    result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                             "stronghold_full_java_layouts", "--", "--ignored", "--nocapture"],
                            cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE,
                            env={**os.environ, "FERRITE_STRONGHOLDS": str(fresh)})
    print(result.stdout, flush=True)
    if "1 passed" not in result.stdout or "60 stronghold starts, 9711 pieces" not in result.stdout:
        raise RuntimeError("Missing fresh stronghold layout comparison")
    result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                             "world::generator::structures::tests::start_predicates_match_java_across_four_worlds",
                             "--", "--exact"], cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE)
    print(result.stdout, flush=True)
    if "1 passed" not in result.stdout:
        raise RuntimeError("Missing structure start comparison")
    villages = work / "villages.txt"
    subprocess.run([*java, "villages", "96", villages, "12345", "1", "-42", "9223372036854775807"],
                   cwd=work, check=True, timeout=120)
    fixture = ROOT / "crates/ferrite-server/data/villages-1.7.10.txt"
    if villages.read_text(encoding="utf-8").splitlines() != fixture.read_text(encoding="utf-8").splitlines():
        raise ValueError("Java village layouts differ from the checked-in fixture")
    wide = work / "villages-wide.txt"
    subprocess.run([*java, "villages", "256", wide, "0", "-9223372036854775808", "987654321",
                    "-17", "34567", "-983204"], cwd=work, check=True, timeout=120)
    result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                             "world::generator::structures::village::tests::java_village_layouts",
                             "--", "--exact"], cwd=ROOT, check=True, text=True, stdout=subprocess.PIPE,
                            env={**os.environ, "FERRITE_ORACLE_VILLAGES": str(wide)})
    print(result.stdout, flush=True)
    if "1 passed" not in result.stdout:
        raise RuntimeError("Missing village layout comparison")
    env = os.environ.copy()
    env.pop("FERRITE_ORACLE_WITHOUT_STRUCTURES", None)
    layouts = work / "mines.txt"
    subprocess.run([*java, "mines", "96", layouts, "12345", "1", "-42", "9223372036854775807"],
                   cwd=work, check=True, timeout=120)
    result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                             "world::generator::structures::mine::tests::java_mine_layouts",
                             "--", "--exact", "--ignored", "--nocapture"], cwd=ROOT, check=True,
                            env=dict(env, FERRITE_MINE_LAYOUTS=str(layouts)), text=True, stdout=subprocess.PIPE)
    print(result.stdout, flush=True)
    if "1 passed" not in result.stdout:
        raise RuntimeError("Missing mine layout comparison")

    def dump(case):
        mode, seed, x, z, side, structures = case
        path = work / f"{mode}-{seed}-{x}-{z}-{int(structures)}.bin"
        args = [str(seed), str(x), str(z), str(side), str(side)]
        if mode != "raw":
            args.append(str(int(structures)))
        # Separate working directories keep server log files independent.
        directory = path.with_suffix("")
        directory.mkdir()
        subprocess.run([*java, mode, *args, path], cwd=directory, check=True, timeout=120)
        if mode == "isolated" and not Path(f"{path}.chests").is_file():
            raise ValueError(f"Missing chest inventory for {path.name}")
        if mode == "isolated" and not Path(f"{path}.witches").is_file():
            raise ValueError(f"Missing witch inventory for {path.name}")
        if mode in ("village", "isolated") and not Path(f"{path}.villagers").is_file():
            raise ValueError(f"Missing villager inventory for {path.name}")
        return path

    with ThreadPoolExecutor(max_workers=2) as pool:
        paths = list(pool.map(dump, CASES))
    for (mode, seed, x, z, side, structures), path in zip(CASES, paths):
        print(path.name, flush=True)
        case_env = dict(env, FERRITE_GEN_SEED=str(seed), FERRITE_ORACLE=str(path))
        if mode == "isolated" and structures:
            case_env["FERRITE_ORACLE_WITHOUT_STRUCTURES"] = str(work / f"{mode}-{seed}-{x}-{z}-0.bin")
        result = subprocess.run(["cargo", "test", "--release", "-p", "ferrite-server", "--lib",
                                 "world::generator::" + TESTS[mode], "--", "--exact", "--ignored",
                                 "--nocapture"], cwd=ROOT, env=case_env, text=True, stdout=subprocess.PIPE)
        print(result.stdout, flush=True)
        result.check_returncode()
        if "1 passed" not in result.stdout:
            raise RuntimeError(f"No matching test for {mode}")
    seeds = sorted({case[1] for case in CASES})
    print(f"Overworld: {len(paths)} chunk cases passed; {len(seeds)} seeds: {seeds}", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("jar", type=Path)
    args = parser.parse_args()
    (ROOT / "target").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=ROOT / "target", prefix="ferrite-d12-") as directory:
        verify(args.jar.resolve(), Path(directory))
