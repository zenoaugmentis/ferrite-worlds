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
        walked = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        self.assertEqual((list(walked["lags"]), walked["required"]), ([first], 18))
        self.assertEqual(walked["missing"], rest)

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
        walked = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        held_row = [ms for c, ms in walked["lags"].items() if c[0] == 34]
        self.assertEqual((walked["missing"], walked["early"]), ([], []))
        self.assertLess(max(held_row), 200)
        bot.teleports = []
        lags = session.chunk_lag(bot, 0.0, (462.5, -540.5))["lags"]
        self.assertGreater(min(ms for c, ms in lags.items() if c[0] == 34), 4000)

    def held_once(self, arrive):
        """A walk east from 462.5 to 482.5 where the move to 480.1 (the
        one that moves the view into chunk 30) is answered by a correction
        back to 479.9; the next move, already in flight, is ignored too; the
        bot echoes 479.9 and walks on. `arrive(required)` gives the frames:
        [(column, time)]."""
        path = walk(462.5, 479.9, -540.5)
        t = path[-1][0]
        rejected = [(t + 0.05, 480.1, -540.5), (t + 0.10, 480.3, -540.5)]
        correction = (t + 0.11, (479.9, 4.0, -540.5))
        echo = (t + 0.11, 479.9, -540.5)
        path += rejected + [echo] + walk(479.9, 482.5, -540.5, t + 0.11)
        bot = fake_bot(path=path)
        bot.teleports = [correction]
        kept = session.kept_path(bot, 0.0)
        bot.frames = [(at, *column(*c))
                      for c, at in arrive(session.required_columns(kept, 0.0, (462.5, -540.5)))]
        return bot, rejected, kept

    def test_rejected_moves_are_left_out_of_both_sides(self):
        bot, rejected, kept = self.held_once(lambda required: [(c, t + 0.05)
                                                               for c, t in required.items()])
        self.assertFalse(set(rejected) & set(kept))
        self.assertEqual(len(kept), len(bot.path) - 2)
        walked = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        self.assertEqual((walked["required"], walked["missing"], walked["early"]), (18, [], []))
        # Chunk 30's row (x 34) comes into reach with the first kept move
        # in chunk 30, which is also the one that moves the view.
        self.assertEqual({ms for c, ms in walked["lags"].items() if c[0] == 34}, {50})

    def test_a_column_of_a_rejected_move_is_not_required(self):
        # Before: the expected set took every sent position and the reach
        # only kept ones; a column that came but was brought in reach only
        # by a rejected move had no reach time (KeyError).
        bot, rejected, _ = self.held_once(lambda required: [(c, t + 0.05)
                                                            for c, t in required.items()])
        everything = session.required_columns(bot.path, 0.0, (462.5, -540.5))
        kept = session.required_columns(session.kept_path(bot, 0.0), 0.0, (462.5, -540.5))
        self.assertLess(everything[(34, -34)], kept[(34, -34)])
        walked = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        self.assertEqual(len(walked["lags"]), walked["required"])

    def test_no_negative_lag(self):
        # Before: the reach could come from a later kept move than the
        # sent position the expected set took, and a column that came in
        # between had a negative lag. A column the server sent before any
        # kept move brought it in reach is reported, not counted.
        bot, _, _ = self.held_once(lambda required: [(c, t + 0.05)
                                                     for c, t in required.items()])
        _, packet_id, payload = bot.frames[0]
        bot.frames[0] = (0.01, packet_id, payload)
        walked = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        self.assertTrue(all(ms >= 0 for ms in walked["lags"].values()))
        self.assertEqual(len(walked["early"]), 1)

    def test_columns_from_before_the_walk_do_not_count(self):
        bot, _, _ = self.held_once(lambda required: [(c, -1.0) for c in required])
        walked = session.chunk_lag(bot, 0.0, (462.5, -540.5))
        self.assertEqual(len(walked["missing"]), 18)

    def test_correction_elsewhere_falls_back_to_the_window(self):
        path = walk(462.5, 482.5, -540.5)
        bot = fake_bot(path=path)
        t = path[40][0]
        bot.teleports = [(t + 0.06, (470.0, 4.0, -540.5))]   # not a sent position
        kept = session.kept_path(bot, 0.0)
        gone = [p for p in path if p not in kept]
        self.assertTrue(gone and all(p[0] < t + 0.06 <= p[0] + session.REJECTED for p in gone))

    def test_hop_moves_the_view_twice(self):
        for managed in ((461.5, -547.5), (462.5, -540.5), (430.0, -540.5), (462.5, -500.0)):
            for _, start, _ in session.BOTS:
                hop = session.hop_for(managed, start)
                self.assertEqual(session.moved_view(managed, hop), (hop[0], hop[2]))
                self.assertEqual(session.moved_view((hop[0], hop[2]), start), (start[0], start[2]))

    def test_hop_keeps_away_from_the_delayed_column(self):
        for managed in ((430.0, -540.5), (461.5, -547.5)):
            for _, start, _ in session.BOTS:
                hop = session.hop_for(managed, start, session.DELAYED)
                self.assertNotIn(session.DELAYED, session.view_of(session.chunk_of(hop[0], hop[2])))
                self.assertEqual(session.moved_view(managed, hop), (hop[0], hop[2]))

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
