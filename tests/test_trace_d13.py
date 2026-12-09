"""The scheduled-tick checks of the D13 trace script on controlled data
(no server)."""

import gzip
import tempfile
import unittest
from pathlib import Path

from tools import anvil_1710 as anvil
from tools import trace_d13 as trace


def bare_chunk(cx, cz):
    level = {"xPos": anvil.Tag(anvil.INT, cx), "zPos": anvil.Tag(anvil.INT, cz),
             "Sections": anvil.Tag(anvil.LIST, (anvil.COMPOUND, []))}
    root = anvil.Tag(anvil.COMPOUND, {"Level": anvil.Tag(anvil.COMPOUND, level)})
    return anvil.nbt_encode("", root)


def write_world(directory, lists=None, age=0):
    """Region files with the WRITTEN chunks, their TileTicks from ``lists``
    ({chunk: [(i, x, y, z, t, p)]}), and a level.dat at world age ``age``."""
    regions = {}
    for cx, cz in trace.WRITTEN:
        root_name, root = anvil.nbt_decode(bare_chunk(cx, cz))
        entries = (lists or {}).get((cx, cz))
        if entries is not None:
            items = [anvil.Tag(anvil.COMPOUND, {k: anvil.Tag(anvil.INT, v) for k, v in
                                                zip("ixyztp", entry)}) for entry in entries]
            root["Level"].value["TileTicks"] = anvil.Tag(anvil.LIST, (anvil.COMPOUND, items))
        blob = anvil.ChunkBlob(anvil.ZLIB, anvil.nbt_encode(root_name, root))
        regions.setdefault(anvil.region_file_name(cx, cz), {})[anvil.chunk_index(cx, cz)] = blob
    (directory / "region").mkdir(parents=True)
    for name, chunks in regions.items():
        (directory / "region" / name).write_bytes(anvil.write_region(chunks))
    data = {"Time": anvil.Tag(anvil.LONG, age), "DayTime": anvil.Tag(anvil.LONG, age)}
    root = anvil.Tag(anvil.COMPOUND, {"Data": anvil.Tag(anvil.COMPOUND, data)})
    (directory / "level.dat").write_bytes(gzip.compress(anvil.nbt_encode("", root)))


class ExpectedLists(unittest.TestCase):
    def test_vanilla_rules(self):
        expected = trace.expected_lists()
        home = expected[(30, -29)]
        # Lower priority first, then file order; duplicates, the other
        # repeater form, air, unknown and overdue entries gone.
        self.assertEqual(home[0][:5], (1, 483, 70, -460, -1))
        self.assertEqual([e[1:4] for e in home[1:3]], [(481, 70, -460), (482, 70, -460)])
        self.assertEqual(len(home), 14)
        self.assertNotIn(94, [e[0] for e in home])
        self.assertIn((12, 487, 70, -460, 0, 90), home)
        # The window: two blocks into the chunks at lower x and z only.
        self.assertEqual(expected[(32, -29)], [(1, 510, 70, -460, 0, 10)])
        self.assertIsNone(expected[(29, -29)])
        self.assertIsNone(expected[(30, -30)])
        corner = (1, 494, 70, -449)
        self.assertEqual([pos for pos, rows in expected.items()
                          if rows and any(r[:4] == corner for r in rows)],
                         [(30, -29), (31, -29), (30, -28), (31, -28)])


class Injection(unittest.TestCase):
    def test_entries_go_into_their_chunks_in_file_order(self):
        with tempfile.TemporaryDirectory() as tmp:
            world = Path(tmp)
            write_world(world)
            trace.inject_ticks(world)
            found, _ = trace.tick_lists_of(world, trace.WRITTEN)
            for source, entries in trace.INJECTED:
                got = [(e["i"], e["x"], e["y"], e["z"], e["t"], e["p"]) for e in found[source]]
                self.assertEqual(got, [(i, x, y, z, t, p or 0) for i, x, y, z, t, p in entries])
            self.assertIsNone(found[(32, -29)])


class Normalization(unittest.TestCase):
    def snapshot(self, tmp, age, shift=0):
        """What a server following vanilla saves at world age ``age``, the
        sources loaded at age 0 (and source B ``shift`` ticks later)."""
        lists = {}
        for pos, rows in trace.expected_lists().items():
            if rows is None:
                continue
            entries = []
            for i, x, y, z, p, rel in rows:
                source, _ = trace.source_of()[0][(i, x, y, z)]
                ref_t = dict(trace.INJECTED)[source][0][4]
                due = ref_t + rel + (shift if source == (31, -29) else 0)
                entries.append((i, x, y, z, due - age, p))
            lists[pos] = entries
        directory = Path(tmp) / f"save-{age}"
        write_world(directory, lists, age)
        return directory

    def test_a_vanilla_save_normalizes_to_the_expected_lists(self):
        with tempfile.TemporaryDirectory() as tmp:
            lists, due = trace.normalized(self.snapshot(tmp, 1500))
            self.assertEqual(lists, trace.expected_lists())
            # Another save later: the same due times.
            _, later = trace.normalized(self.snapshot(tmp, 1700))
            self.assertEqual(due, later)

    def test_a_late_load_only_shifts_its_own_source(self):
        with tempfile.TemporaryDirectory() as tmp:
            lists, _ = trace.normalized(self.snapshot(tmp, 1500, shift=7))
            self.assertEqual(lists, trace.expected_lists())


if __name__ == "__main__":
    unittest.main()
