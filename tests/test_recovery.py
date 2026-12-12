"""Abrupt process exit, live service and publication boundary tests."""
import json
import subprocess

from test_core import CoreFixture


class RecoveryTests(CoreFixture):
    def setUp(self):
        super().setUp()
        for name in ("alpha","zeta"):
            self.add(name,kind="service",payload={"services/"+name:b"fixture "+name.encode()})
        self.call("first-boot")
        self.call("install","alpha","zeta")
        self.call("service","enable","alpha")
        self.current = self.state/"current"
        self.previous = self.state/"previous"
        self.identities = (self.current.readlink(), self.previous.readlink())
        self.generations = self.state/"generations"
        self.initial_dirs = set(self.generations.iterdir())

    def running(self):
        return {p.name.removeprefix("test-") for p in self.state.glob("test-*") if p.read_bytes()==b"running"}

    def crash(self, stage, *args):
        fault = self.root/"crash-at"
        fault.write_text(stage)
        try:
            result = subprocess.run([self.binary, "--fixture", self.root, *args],
                                    capture_output=True, timeout=20)
            self.assertEqual(result.returncode,86,(stage,result.stdout))
        finally:
            fault.unlink()

    def assert_restored(self):
        self.assertEqual((self.current.readlink(),self.previous.readlink()),self.identities)
        self.assertEqual(self.running(), {"alpha"})
        self.assertEqual(self.call("verify")["receipt"]["selection"]["enabled"], ["alpha"])
        self.assertEqual(set(self.generations.iterdir()),self.initial_dirs)
        self.assertFalse((self.state/"activation.json").exists())

    def test_safe_stops_live_and_unlisted_services_despite_lost_metadata(self):
        self.call("service","start","zeta")
        (self.state/"test-obsolete").write_bytes(b"running")
        unrelated = self.state/"unrelated"
        unrelated.write_bytes(b"running")
        for directory in (self.current,self.previous):
            (directory/"receipt.json").unlink()
        (self.base/"release.pub").unlink()
        (self.root/"hardware.json").unlink()
        self.assertEqual(self.running(),{"alpha","zeta","obsolete"})
        result = self.call("recover","safe")
        self.assertEqual(result["plan"]["order"],[])
        self.assertEqual(self.running(),set())
        self.assertEqual(unrelated.read_bytes(),b"running")

    def test_bad_active_never_replaces_last_known_good(self):
        saved=self.previous.readlink()
        (self.current/"receipt.json").unlink()
        self.call("recover","safe")
        self.assertEqual(self.previous.readlink(),saved)
        self.call("rollback")
        self.assertEqual(self.current.readlink(),saved)
        self.call("verify")

    def test_partial_start_failure_restores_existing_running_set_and_both_pointers(self):
        (self.root/"fail-start-zeta").touch()
        self.call("service","enable","zeta",error="service_failed")
        self.assert_restored()
        events=[json.loads(line)["event"] for line in (self.state/"audit.jsonl").read_text().splitlines()]
        self.assertEqual(events[-1],"activation_reverted")
        # An enabled but manually stopped service must not be revived by a failed change.
        self.call("service","stop","alpha")
        self.call("service","enable","zeta",error="service_failed")
        self.assertEqual(self.running(),set())
        self.assertEqual((self.current.readlink(),self.previous.readlink()),self.identities)

    def test_interrupt_at_every_publication_boundary(self):
        for phase in ("before-stage","after-stage","before-publish","after-publish","after-services","after-previous"):
            with self.subTest(phase=phase):
                self.crash(phase,"service","enable","zeta")
                if phase not in ("before-stage","after-stage"):
                    self.call("capabilities",error="activation_pending")
                if phase=="after-services":
                    self.assertEqual(self.running(),{"alpha","zeta"})
                self.call("first-boot")
                self.assert_restored()
                self.call("first-boot")
                self.assert_restored()

    def test_interrupted_rollback_never_deletes_a_confirmed_generation(self):
        self.crash("after-previous","rollback")
        self.call("first-boot")
        self.assert_restored()

    def test_interrupted_import_is_invisible_and_retriable(self):
        path=self.root/"offline"
        self.add("new",payload={"share/data":b"one"},directory=path)
        self.crash("before-import","import",str(path))
        self.assertTrue((self.state/"catalogue/.preparing").is_dir())
        self.assertNotIn("new@1.0.0",{p["id"] for p in self.call("catalogue")["packages"]})
        self.call("import",str(path))
        self.assertFalse((self.state/"catalogue/.preparing").exists())
        self.call("install","new")
        self.assertTrue(self.call("verify")["verified_payloads"])

    def test_interrupted_safe_never_resumes_optional_services(self):
        self.crash("after-publish","recover","safe")
        self.assertEqual(self.running(),set())
        self.call("first-boot")
        self.assertEqual(self.running(),set())
        self.assertEqual(self.call("verify")["plan"]["order"],[])

    def test_forced_safe_discards_unreadable_intent_without_starting_services(self):
        self.crash("after-services","service","enable","zeta")
        intent=self.state/"activation.json"
        intent.write_text("broken")
        self.call("first-boot",error="invalid_intent")
        self.assertEqual(self.running(),set())
        self.call("recover","safe")
        self.assertEqual(self.call("verify")["plan"]["order"],[])
        self.assertEqual(self.running(),set())
        self.assertFalse(intent.exists())

    def test_normal_boot_fails_closed_without_release_trust_or_inventory(self):
        for file in (self.base/"release.pub",self.root/"hardware.json"):
            with self.subTest(file=file.name):
                old=file.read_bytes()
                file.unlink()
                empty=self.call("first-boot")
                self.assertEqual(empty["plan"]["order"],[])
                self.assertEqual(self.running(),set())
                file.write_bytes(old)
                self.call("recover",self.identities[0].name)
                self.assertEqual(self.running(),{"alpha"})

    def test_zero_space_safe_still_stops_every_optional_unit(self):
        (self.root/"available-bytes").write_text("0")
        self.call("recover","safe",error="insufficient_space")
        self.assertEqual(self.running(),set())
        self.assertFalse((self.generations/".preparing").exists())
