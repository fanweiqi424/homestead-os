"""Regression tests for the development-only host check."""
from pathlib import Path
import io
import subprocess
import tempfile
import unittest
from unittest.mock import patch
import check
import reporting


def transcript():
    return (b"test_action (test_policy.Policy.test_action) ... ok\n"
            b"test_reject (test_policy.Policy.test_reject) ... ok\n\n" +
            b"-"*70 + b"\nRan 2 tests in 0.375s\n\nOK\n")


class ReportingTests(unittest.TestCase):
    def test_independent_suites_run_after_failure_or_non_ascii_diagnostics(self):
        warning = "SECURITY  Δ isolation\n".encode()
        failure = b"error[E0133]: access\n" * 40
        for samples, status in [([(1, failure), (0, warning)], 1), ([(0, warning)], 0)]:
            samples.extend([(0, transcript())] * (len(check.TESTS) - len(samples)))
            replies = [subprocess.CompletedProcess([],rc,data) for rc,data in samples]
            vocab = {bytes([n]):n for n in range(256)}
            with patch.object(check.subprocess, "run", side_effect=replies) as runner, \
                 patch.object(check,"load_vocab",return_value=vocab), \
                 patch.object(check.sys,"argv",["check.py","--count","unused"]), \
                 patch.object(check.sys,"stdout",io.TextIOWrapper(io.BytesIO())) as output:
                self.assertEqual(check.main(),status)
                self.assertEqual(runner.call_count, len(check.TESTS))
                output.flush()
                actual = output.buffer.getvalue()
                self.assertIn(warning,actual)
                self.assertIn(b"reference 2 passed",actual)
                if status:
                    self.assertIn(failure,actual)
                self.assertIn(b"unavailable",actual)

    def test_shorten_only_an_exact_complete_pass(self):
        self.assertEqual(reporting.render("policy", 0, transcript()), b"policy 2 passed in 0.375s\n")
        self.assertEqual(reporting.render("policy", 0, transcript(), full=True), transcript())

    def test_errors_warnings_and_findings_survive_byte_for_byte(self):
        good = transcript()
        for line in (b"warning: overflow\n", b"error[E0123]: missing\n" * 80,
                     b"SECURITY: missing signature\n", b"FAIL: test_reject\n",
                     b"\x1b[31mfailure\x1b[0m\n", b"\xff\n"):
            for code in (0,1,101,-9):
                for out in (line+good,good+line,good.replace(b"\nRan",b"\n"+line+b"Ran")):
                    self.assertEqual(reporting.render("policy", code, out), out)

    def test_partial_duplicate_skipped_or_inconsistent_runs_stay_visible(self):
        good = transcript()
        for raw in (b"", good[:-1], good.replace(b"2 tests",b"3 tests"),
                    good.replace(b"reject",b"action"),good.replace(b"... ok",b"... skipped"),
                    good.replace(b".test_reject)",b".test_other)"), good+good):
            self.assertEqual(reporting.render("policy",0,raw),raw)
        self.assertEqual(reporting.render("policy",101,good),good)

    def test_reject_nonpublic_or_unverified_vocabularies(self):
        with tempfile.TemporaryDirectory() as tmp:
            p = Path(tmp)/"fake"
            p.write_bytes(b"invalid bytes")
            with self.assertRaises(ValueError):
                reporting.load_vocab(p)
            linked = p.with_name("linked")
            linked.symlink_to(p)
            with self.assertRaises(ValueError):
                reporting.load_vocab(linked)

    def test_ascii_byte_pair_count_never_guesses(self):
        vocab={bytes([k]):k for k in range(256)}
        vocab.update({b"ab":256,b"abc":257,b"abca":258})
        self.assertEqual(reporting.tokens(b"abcabc",vocab),2)
        self.assertEqual(reporting.tokens(b"a1b2",vocab),4)
        self.assertEqual(reporting.tokens(b"abc abc",vocab),3)
        with self.assertRaises(ValueError):
            reporting.tokens("測試".encode(),vocab)
        with self.assertRaises(ValueError):
            reporting.tokens(b"<|endoftext|>",vocab)

if __name__ == "__main__":
    unittest.main()
