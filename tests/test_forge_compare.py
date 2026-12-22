"""The optional kernel comparison never counts as a Forge acceptance boot."""
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
import forge_compare
import homestead
import summarize


class DotComparisonTests(unittest.TestCase):
    def setUp(self):
        self.trial = dict(iterations=65536, answers=forge_compare.answers(),
                          series={n: [[2000, 1000]] * 8 for n in ("64", "256")})

    def parse(self, trial, exit_code=0, suffix="DOT_OK\nPower down"):
        return homestead.parse_dot_comparison("DOT_RESULT " + json.dumps(trial) + "\n" + suffix, exit_code)

    def test_requires_all_lengths_matched_trials_and_clean_exit(self):
        self.assertEqual(len(self.trial["answers"]), 256)
        self.assertEqual(self.parse(self.trial), self.trial)
        values, series = self.trial["answers"], self.trial["series"]
        wrong = values.copy()
        wrong[63] += 1
        for change in (dict(answers=values[:-1]), dict(answers=wrong),
                       dict(series=series | {"64": series["64"][:-1]}),
                       dict(series={"64": series["64"]}),
                       dict(series=series | {"256": [[1, True], *series["256"][1:]]}),
                       dict(iterations=1), dict(extra=1)):
            with self.assertRaises(RuntimeError):
                self.parse(self.trial | change)
        with self.assertRaises(RuntimeError):
            self.parse(self.trial, 1)
        for suffix in ("Power down", "DOT_OK", "DOT_RESULT {}\nDOT_OK\nPower down",
                       "DOT_FAILED 4\nDOT_OK\nPower down", "NOT_DOT_OK\nPower down"):
            with self.subTest(suffix=suffix), self.assertRaises(RuntimeError):
                self.parse(self.trial, suffix=suffix)

    def test_pairs_each_time_before_summarizing_and_rejects_mixed_binaries(self):
        row = dict(self.trial, revision="1"*64, acceleration="hvf", probe_sha256="a"*64)
        row["series"]["64"] = [[200, 100], [200, 50], [1000, 500], [1000, 250]] * 2
        result = forge_compare.summary([row], summarize.describe)
        self.assertEqual(result["64"]["paired_ratio"]["median"], 3)
        self.assertEqual(result["256"]["calls_per_implementation"], 8 * 65536)
        for change in (dict(acceleration="tcg"), dict(probe_sha256="b"*64), dict(revision="2"*64)):
            with self.assertRaises(ValueError):
                forge_compare.summary([row, row | change], summarize.describe)
        with self.assertRaises(ValueError):
            forge_compare.summary([row | {"probe_sha256": "unverified"}], summarize.describe)
