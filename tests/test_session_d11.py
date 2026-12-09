"""The checks of the D11 session script on controlled data (no server)."""

import struct
import tempfile
import time
import unittest
from pathlib import Path

from tools import anvil_1710 as anvil
from tools import session_d11 as session


def column(x, z):
    """A Chunk Data packet that loads column (x, z)."""
    return 0x21, struct.pack(">ii?HHi", x, z, True, 1, 0, 0)


def unload(x, z):
    return 0x21, struct.pack(">ii?HHi", x, z, True, 0, 0, 0)


def fake_bot(frames=(), path=()):
    bot = session.Bot.__new__(session.Bot)
    bot.name = "Test"
    bot.started = time.monotonic()
    bot.frames = [(t, packet_id, payload) for t, (packet_id, payload) in frames]
    bot.path = list(path)
    bot.teleports = []
    return bot


def walk(start, end, z, t0=0.0):
    """Positions of a straight walk east at walking speed, one per tick."""
    path, x, t = [], start, t0
    while x < end:
        x = min(end, x + session.STEP)
        t += session.TICK
        path.append((t, x, z))
    return path


class ViewTests(unittest.TestCase):
    def test_chunk_is_cut_toward_zero_as_vanilla(self):
        self.assertEqual(session.chunk_of(-0.5, -16.5), (0, -1))
        self.assertEqual(session.chunk_of(462.5, -540.5), (28, -34))

    def test_view_waits_for_every_column(self):
        expected = session.view_of((0, 0))
        bot = fake_bot([(0.1, column(0, 0))])
        with self.assertRaises(TimeoutError):
            bot.wait_view(expected, timeout=0.2)
        bot.frames += [(0.2 + i / 100, *column(*c)) for i, c in enumerate(sorted(expected))]
        last = bot.wait_view(expected, timeout=0.2)
        self.assertAlmostEqual(last, 0.2 + (len(expected) - 1) / 100)

    def test_unloaded_column_is_not_in_the_view(self):
        bot = fake_bot([(0.1, column(0, 0)), (0.2, unload(0, 0))])
        with self.assertRaises(TimeoutError):
            bot.wait_view({(0, 0)}, timeout=0.1)

    def test_populated_columns_only(self):
        populated = anvil.fixture_root()
        bare = anvil.fixture_root()
        bare["Level"].value["TerrainPopulated"] = anvil.Tag(anvil.BYTE, 0)
        dark = anvil.fixture_root()
        del dark["Level"].value["LightPopulated"]
        region = anvil.write_region({
            anvil.chunk_index(1, 2): anvil.ChunkBlob(anvil.ZLIB, anvil.nbt_encode("", populated)),
            anvil.chunk_index(3, 2): anvil.ChunkBlob(anvil.ZLIB, anvil.nbt_encode("", bare)),
            anvil.chunk_index(5, 2): anvil.ChunkBlob(anvil.ZLIB, anvil.nbt_encode("", dark)),
        })
        with tempfile.TemporaryDirectory() as world:
            (Path(world) / "region").mkdir()
            (Path(world) / "region" / "r.-1.0.mca").write_bytes(region)
            self.assertEqual(session.populated(world), {(-31, 2)})


class WalkTests(unittest.TestCase):
    def test_join_view_is_where_the_player_was_added(self):
        # Two join positions 4 blocks apart over a chunk border: the view
        # stays at the first, as vanilla's PlayerManager keeps it.
        bot = fake_bot()
        bot.teleports = [(0.0, (461.5, 4.0, -547.5)), (0.01, (461.5, 4.0, -543.5))]
        bot.echo = lambda at, on_ground: None
        at, _ = bot.wait_spawn(timeout=1, quiet=0.0)
        self.assertEqual(at, (461.5, 4.0, -543.5))
        self.assertEqual(bot.managed, (461.5, -547.5))

    def test_short_teleport_keeps_the_view(self):
        # 4 blocks into the next chunk: the view stays (as vanilla's tp).
        self.assertEqual(session.moved_view((461.5, -547.5), (461.5, 4.0, -543.5)),
                         (461.5, -547.5))
        self.assertEqual(session.moved_view((461.5, -553.5), (461.5, 4.0, -543.5)),
                         (461.5, -543.5))

    def test_view_moves_at_chunk_borders_after_eight_blocks(self):
        path = walk(462.5, 558.5, -540.5)
        required = session.required_columns(path, 0.0, (462.5, -540.5))
        # From chunk 28 to 34: columns 33..38 of the nine rows are new.
        self.assertEqual(set(required),
                         {(x, z) for x in range(33, 39) for z in range(-38, -29)})

    def test_eight_blocks_in_one_chunk_move_nothing(self):
        path = walk(464.5, 479.5, -540.5)
        self.assertEqual(session.required_columns(path, 0.0, (464.5, -540.5)), {})

    def test_missing_columns_are_reported_not_dropped(self):
        path = walk(462.5, 482.5, -540.5)
        required = session.required_columns(path, 0.0, (462.5, -540.5))
        self.assertEqual(len(required), 18)
        first, *rest = sorted(required)
        bot = fake_bot([(5.0, column(*first))], path)
        lags, count, missing = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        self.assertEqual((list(lags), count), ([first], 18))
        self.assertEqual(missing, rest)

    def test_lag_counts_from_positions_the_server_kept(self):
        # Held at x 479.9 for 5 s: moves into chunk 30 are answered by a
        # correction and do not bring its columns in reach.
        path = walk(462.5, 479.9, -540.5)
        t = path[-1][0]
        corrections = []
        for _ in range(50):
            t += session.TICK
            path.append((t, 480.1, -540.5))
            t += session.TICK
            corrections.append((t, (479.9, 4.0, -540.5)))
            path.append((t, 479.9, -540.5))
        kept = t + session.TICK
        path += walk(479.9, 482.5, -540.5, kept - session.TICK)
        required = session.required_columns(path, 0.0, (462.5, -540.5))
        # Chunk 30's new row (x 34) comes once the server keeps the move.
        bot = fake_bot([(kept + 0.1 if c[0] == 34 else t + 0.1, column(*c))
                        for c, t in required.items()], path)
        bot.teleports = corrections
        lags, _, missing = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        held_row = [ms for c, ms in lags.items() if c[0] == 34]
        self.assertEqual(missing, [])
        self.assertLess(max(held_row), 200)
        bot.teleports = []
        lags, _, _ = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        self.assertGreater(min(ms for c, ms in lags.items() if c[0] == 34), 4000)

    def test_unpopulated_columns_are_not_required(self):
        path = walk(462.5, 482.5, -540.5)
        sendable = {(x, z) for x in range(0, 64) for z in range(-64, 0)}
        required = session.required_columns(path, 0.0, (462.5, -540.5), sendable)
        self.assertEqual(len(required), 18)
        sendable -= {(33, -34)}
        required = session.required_columns(path, 0.0, (462.5, -540.5), sendable)
        self.assertEqual(len(required), 17)


if __name__ == "__main__":
    unittest.main()
