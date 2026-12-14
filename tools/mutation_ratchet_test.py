# SPDX-License-Identifier: Apache-2.0
"""Negative tests of tools/mutation_ratchet.py (no build needed): python3 -I -m unittest discover tools"""
import pathlib
import sys
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import mutation_ratchet as r  # noqa: E402

MUT = HERE.parent / "open/crates/oliviadb-dli/src/mutation.rs"


def entries(path):
    out = []
    for raw in pathlib.Path(path).read_text().splitlines():
        s = raw.strip()
        if s and not s.startswith("#"):
            out.append(tuple(s.split()))
    return out


class Ratchet(unittest.TestCase):
    def test_committed_ratchet_is_complete(self):
        ids = r.declared_ids(MUT)
        self.assertEqual(len(ids), 19)
        self.assertEqual(r.completeness_errors(ids, entries(HERE / "dli-mutation-ratchet.txt")), [])

    def test_fault_absent_from_ratchet_fails(self):
        ids = r.declared_ids(MUT)
        e = [x for x in entries(HERE / "dli-mutation-ratchet.txt") if x[1] != "kfb-skip-get"]
        self.assertTrue(any("kfb-skip-get" in m for m in r.completeness_errors(ids, e)))

    def test_unknown_ratchet_line_fails(self):
        ids = r.declared_ids(MUT)
        e = entries(HERE / "dli-mutation-ratchet.txt") + [("x", "no-such-fault", "caught")]
        self.assertTrue(r.completeness_errors(ids, e))

    def test_timeout_is_a_hang_not_a_catch(self):
        self.assertEqual(r.verdict_for_core(124), "hang")
        self.assertEqual(r.verdict_for_core(101), "caught")
        self.assertEqual(r.verdict_for_core(0), "missed")

    def test_hang_fails_even_for_a_missed_entry(self):
        self.assertTrue(r.failures([("c", "m", "hang")], {"m": "missed"}))
        self.assertTrue(r.failures([("c", "m", "missed")], {"m": "caught"}))
        self.assertEqual(r.failures([("c", "m", "caught")], {"m": "missed"}), [])


if __name__ == "__main__":
    unittest.main()
