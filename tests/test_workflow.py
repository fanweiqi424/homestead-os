import importlib.util
import hashlib
import io
import json
from forge_report import measurements
from pathlib import Path
import tarfile
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parent.parent


def load(name):
    spec = importlib.util.spec_from_file_location(name, ROOT / "scripts" / (name + ".py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


builder = load("builder")
host = load("homestead")


class WorkflowTests(unittest.TestCase):
    def test_portable_config_preserves_authentication(self):
        sanitized = (ROOT / "homestead_defconfig").read_text()
        local = 'BR2_TARGET_ENABLE_ROOT_LOGIN=y\nBR2_TARGET_GENERIC_ROOT_PASSWD="local-only-test-placeholder"\n'
        rendered = builder.render_config(sanitized, Path("/build/staged"), Path("/build"), local)
        values = builder.config_values(rendered)
        self.assertEqual(values["BR2_TARGET_GENERIC_ROOT_PASSWD"], '"local-only-test-placeholder"')
        self.assertEqual(values["BR2_TARGET_ENABLE_ROOT_LOGIN"], "y")
        self.assertEqual(values["BR2_DL_DIR"], '"/build/downloads"')
        self.assertEqual(values["BR2_ROOTFS_OVERLAY"], '"/build/staged/homestead-overlay"')
        self.assertNotIn("/workspace/", rendered)
        self.assertNotIn("local-only-test-placeholder", sanitized)

    def test_fresh_config_has_no_root_login(self):
        result = builder.render_config((ROOT / "homestead_defconfig").read_text(), Path("/a"), Path("/b"))
        self.assertEqual(builder.config_values(result)["BR2_TARGET_ENABLE_ROOT_LOGIN"], "n")

    def test_rejects_authentication_in_versioned_recipe(self):
        with self.assertRaises(ValueError):
            builder.render_config('BR2_TARGET_ENABLE_ROOT_LOGIN=y\n', Path("/a"), Path("/b"))
        with self.assertRaises(ValueError):
            builder.render_config('# BR2_TARGET_ENABLE_ROOT_LOGIN is not set\nBR2_TARGET_GENERIC_ROOT_PASSWD="test"', Path("/a"), Path("/b"))

    def test_inputs_are_repeatable_and_unpack(self):
        revision, data = host.inputs()
        self.assertEqual((revision, data), host.inputs())
        with tempfile.TemporaryDirectory() as tmp:
            builder.unpack_inputs(data, Path(tmp))
            self.assertEqual((Path(tmp) / "homestead_defconfig").read_bytes(), (ROOT / "build/core_defconfig").read_bytes())
            self.assertTrue((Path(tmp) / "native/package/homestead-hardware/src/main.rs").is_file())
            self.assertFalse((Path(tmp) / "AGENTS.md").exists())
            self.assertEqual([p.name for p in (Path(tmp) / "docs").rglob("*") if p.is_file()],
                             ["upstream-catalogue.json"])
            self.assertFalse((Path(tmp) / ".git").exists())

    def test_minimal_build_is_independent_of_optional_sdk_and_engineering(self):
        for profile in ("engineering", "core"):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                _, data = host.inputs(profile=profile)
                builder.unpack_inputs(data, root)
                self.assertEqual((root / "build/profile").read_text(), profile)
                self.assertFalse(list(root.rglob("sdk.py")) or list(root.rglob("cmake_local.py")))
                self.assertNotIn("make_media", (root / "native/package/homestead-core/assemble.py").read_text())
                self.assertFalse((root / "native/package/homestead-core/trust.json").exists())
                config = builder.config_values((root / "homestead_defconfig").read_text())
                for flag in ("BR2_PACKAGE_PYTHON3", "BR2_PACKAGE_MAKE", "BR2_TOOLCHAIN_BUILDROOT_FORTRAN"):
                    self.assertEqual(config.get(flag) == "y", profile == "engineering")
                self.assertEqual(bool(list(root.rglob("postgresql.service.d"))), profile == "engineering")
                if profile == "engineering":
                    self.assertEqual((root / "homestead_defconfig").read_bytes(), (ROOT / "homestead_defconfig").read_bytes())
        self.assertNotEqual(host.inputs(profile="core")[0], host.inputs(profile="engineering")[0])

    def test_rejects_unsafe_archive_members_before_writes(self):
        for name, kind in (("../escape", tarfile.REGTYPE), ("/escape", tarfile.REGTYPE),
                           ("homestead-overlay/etc/shadow", tarfile.REGTYPE),
                           ("native/signing.key", tarfile.REGTYPE),
                           ("native/credentials/config", tarfile.REGTYPE),
                           ("homestead-overlay/.env.local", tarfile.REGTYPE),
                           ("homestead-overlay/link", tarfile.SYMTYPE),
                           ("unrelated", tarfile.REGTYPE)):
            with self.subTest(name=name), tempfile.TemporaryDirectory() as tmp:
                data = io.BytesIO()
                with tarfile.open(fileobj=data, mode="w") as tar:
                    item = tarfile.TarInfo(name)
                    item.type = kind
                    tar.addfile(item, io.BytesIO())
                with self.assertRaises(ValueError):
                    builder.unpack_inputs(data.getvalue(), Path(tmp))
                self.assertEqual(list(Path(tmp).iterdir()), [])

    def test_smoke_requires_success_and_clean_shutdown(self):
        good = 'HOMESTEAD_SMOKE ' + json.dumps({'schema_version': 1, 'passed': True, 'checks': dict.fromkeys(host.EXPECTED_SMOKE_CHECKS, True)}) + '\nreboot: Power down\n'
        self.assertTrue(host.parse_smoke(good, 0)["passed"])
        self.assertTrue(host.parse_smoke("\x1b[0m[  OK  ] " + good, 0)["passed"])
        for output, code in (('HOMESTEAD_SMOKE {"passed": true}\nPower down', 0), (good, 1), (good.replace("Power down", "reboot"), 0),
                             (good.replace("true", "false"), 0), (good + good, 0), ("", 0)):
            with self.assertRaises(RuntimeError):
                host.parse_smoke(output, code)

    def test_minimal_smoke_enforces_native_checks_without_python(self):
        self.assertTrue(host.CORE_CHECKS <= host.MINIMAL_CHECKS)
        self.assertNotIn("postgresql", host.MINIMAL_CHECKS)
        def report(keys):
            return "HOMESTEAD_SMOKE " + json.dumps(dict(
                schema_version=1, passed=True, checks=dict.fromkeys(keys, True))) + "\nPower down"
        self.assertTrue(host.parse_smoke(report(host.MINIMAL_CHECKS), 0, minimal=True)["passed"])
        for missing in ("core_no_python", "core_no_engineering", "hardware_diagnostics", "core_rollback"):
            with self.assertRaises(RuntimeError):
                host.parse_smoke(report(host.MINIMAL_CHECKS - {missing}), 0, minimal=True)
        with self.assertRaises(RuntimeError):
            host.parse_smoke(report(host.MINIMAL_CHECKS), 0)
        with self.assertRaises(RuntimeError):
            host.parse_smoke(report(host.EXPECTED_SMOKE_CHECKS), 0, minimal=True)

    def test_vm_has_no_network_and_uses_disposable_overlay(self):
        args = host.qemu_command(Path("/test"), "tcg")
        self.assertEqual(args[args.index("-nic") + 1], "none")
        self.assertIn("snapshot=on", args[args.index("-drive") + 1])
        self.assertEqual(args[args.index("-cpu") + 1], "max")

    def test_security_evidence_requires_isolated_advice_and_enforcement(self):
        checks = dict.fromkeys(host.QA_CHECKS["security"], True)
        def evaluate(checked, size="HOMESTEAD_CIPHERTEXT 67108864 71303168"):
            payload = dict(suite="security", passed=True, error=None, checks=checked)
            return host.parse_qa(size+"\nHOMESTEAD_QA " + json.dumps(payload) + " Power down", 0, "security")
        self.assertEqual(evaluate(checks)["two_bytes"], 71303168)
        for invalid in ("", "HOMESTEAD_CIPHERTEXT 0 0", "HOMESTEAD_CIPHERTEXT 1048576 2097152",
                        "HOMESTEAD_CIPHERTEXT 67108864 67108864", "HOMESTEAD_CIPHERTEXT 67108864 67108865"):
            with self.assertRaises(RuntimeError):
                evaluate(checks, invalid)
        for required in ("content_enforcement", "advisor_disabled", "advisor_isolation",
                         "advisor_floor", "advisor_untrusted", "audit_lock", "policy_rollback",
                         "undo_restore", "restore_preflight", "audit_rotation", "archive_integrity",
                         "checkpoint_reuse", "retention", "quota_policy", "restore_interruption",
                         "checkpoint_repair", "repair_source_pin", "checkpoint_gc_integrity"):
            incomplete = {name: value for name, value in checks.items() if name != required}
            with self.subTest(required=required), self.assertRaises(RuntimeError):
                evaluate(incomplete)

    def test_pilot_qa_requires_bounded_revocation_and_clean_poweroff(self):
        cmd = host.qemu_command(Path("/vm"), "hvf", suite="pilot")
        self.assertEqual(cmd[cmd.index("-nic") + 1], "none")
        self.assertIn("homestead.suite=pilot", cmd[cmd.index("-append") + 1])
        self.assertTrue({"usb_signed_media", "usb_owner_grant", "usb_replay", "usb_removal",
                         "resident_limits","resident_reuse","resident_framing","resident_cancel",
                         "accelerator_denial","virtual_drm_scope",
                         "llama_protocol","llama_model_pin","llama_server_pin","llama_cancel",
                         "llama_inference","llama_isolation","llama_cleanup",
                         "llama_no_fallback", "usb_engine_revoked",
                         "usb_trust_change"} <= host.QA_CHECKS["pilot"])
        for settings in (dict(sdk=True), dict(cycle=1)):
            with self.assertRaises(ValueError):
                host.qemu_command(Path("/vm"), "hvf", suite="pilot", **settings)
        payload = dict(suite="pilot", passed=True, error=None, checks=dict.fromkeys(host.QA_CHECKS["pilot"], True))
        pins = json.loads((ROOT / "build/recipe.json").read_bytes())["pilot_qa"]
        timing = f"HOMESTEAD_INFERENCE {pins['server_sha256']} {pins['fixture_sha256']} 123 456\n"
        line = timing + "HOMESTEAD_REVOKE_MS 271\nHOMESTEAD_USB_REVOKE_MS 198\nHOMESTEAD_QA " + json.dumps(payload) + "\nPower down"
        self.assertEqual(host.parse_qa(line, 0, "pilot")["removal_ms"], 271)
        self.assertEqual(host.parse_qa(line, 0, "pilot")["virtual_usb_ms"],198)
        for bad in (line + line, line.replace("271", "3000"), line.replace("Power down", ""),
                    line.replace(timing,""),timing+line,line.replace(" 123 456"," 0 456"),
                    line.replace(pins["server_sha256"], "0"*64),line.replace(pins["fixture_sha256"], "1"*64),
                    line.replace("198","3000"),line.replace("HOMESTEAD_USB_REVOKE_MS","skipped"),
                    line.replace("pilot_owner", "spurious"), line.replace("true", "1"),
                    line.replace("HOMESTEAD_REVOKE_MS", "unverified")):
            with self.assertRaises(RuntimeError):
                host.parse_qa(bad, 0, "pilot")

    def test_engine_fixture_is_synthetic_pinned_and_separate_from_core(self):
        source = ROOT / "native/package/homestead-core/qa_gguf.py"
        spec = importlib.util.spec_from_file_location("qa_gguf", source)
        model = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(model)
        data = model.fixture()
        self.assertEqual(data[:8], b"GGUF\x03\x00\x00\x00")
        self.assertEqual(data, model.fixture())
        self.assertLess(len(data), 128 * 1024)
        pins = json.loads((ROOT / "build/recipe.json").read_bytes())["pilot_qa"]
        self.assertEqual(hashlib.sha256(data).hexdigest(), pins["fixture_sha256"])
        self.assertNotIn(data, host.inputs()[1])

    def test_inference_cache_requires_matching_archive_license_and_source(self):
        source = ROOT / "native/package/homestead-core/inference.py"
        spec = importlib.util.spec_from_file_location("inference", source)
        engine = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(engine)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            name = "llama.cpp-" + engine.TAG
            archive = root / (engine.TAG + ".tar.gz")
            notice = b"fixture only"
            with tarfile.open(archive, "w:gz") as tar:
                for path, data in [("LICENSE", notice), ("sample", b"data")]:
                    info = tarfile.TarInfo(f"{name}/{path}")
                    info.size = len(data)
                    tar.addfile(info, io.BytesIO(data))
            with self.assertRaisesRegex(ValueError, "source digest"):
                engine.sources(root)
            self.assertFalse((root / name).exists())
            # Only the temporary fixture uses test digests. Never build it.
            with patch.object(engine, "ARCHIVE", engine.digest(archive)):
                with self.assertRaisesRegex(ValueError, "tree or license"):
                    engine.sources(root)
                with patch.object(engine, "LICENSE", hashlib.sha256(notice).hexdigest()):
                    extracted = engine.sources(root)
                    self.assertEqual(extracted, root / name)
                    (extracted / "sample").write_bytes(b"edit")
                    with self.assertRaisesRegex(ValueError, "Changed inference"):
                        engine.sources(root)
                    (extracted / "sample").write_bytes(b"data")
                    (extracted / "extra").write_bytes(b"unreviewed")
                    with self.assertRaisesRegex(ValueError, "tree or license"):
                        engine.sources(root)

    def test_usb_fixture_never_maps_host_devices(self):
        usb = load("virtual_usb")
        base = host.qemu_command(Path("/vm"),"hvf",suite="pilot")
        args = usb.attach(base,Path("/vm/qa"),7,"pins")
        self.assertIn("file=fat:/vm/qa,format=raw,if=none,id=qa-media,readonly=on",args)
        self.assertIn("socket,id=qa-qmp,fd=7",args)
        self.assertTrue(all("usb-host" not in item and "/dev/disk" not in item for item in args))
        for blocked in (host.qemu_command(Path("/vm"),"hvf"), ["user" if a=="none" else a for a in base]):
            with self.assertRaises(ValueError):
                usb.attach(blocked,Path("/vm/qa"),7,"pins")
        try:
            from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey
        except ImportError:
            self.skipTest("Host-only signature verification")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            signer,digest = [part.split("=",1)[1] for part in usb.fixture(root).split()]
            self.assertEqual({p.name for p in root.iterdir()}, {"COVENANT.MAN","COVENANT.SIG"})
            data = (root/"COVENANT.MAN").read_bytes()
            self.assertEqual(hashlib.sha256(data).hexdigest(),digest)
            Ed25519PublicKey.from_public_bytes(bytes.fromhex(signer)).verify((root/"COVENANT.SIG").read_bytes(),data)

    def test_forge_benchmark_uses_the_selected_review_and_an_independent_answer(self):
        metrics = measurements(host)
        for field, name in (("binomial", "FORGE_QA"), ("dot", "DOT_QA")):
            pin = getattr(host, name)
            # Select the second reviewed case and give it a deliberately wrong
            # claimed answer. The acceptance oracle must recompute the result.
            cases = pin["cases"].copy()
            cases[1] = cases[1] | {"expected": "12345"}
            with self.subTest(tool=field), patch.object(host, name, pin | {"cases":cases, "benchmark":1}):
                with self.assertRaises(RuntimeError):
                    host.forge_measurements(metrics)
                if field == "binomial":
                    trial = metrics["benchmark"] | {"n":5, "k":2}
                    selected = metrics | {"benchmark":trial, "result":"10"}
                    claim = selected | {"result":"12345"}
                else:
                    dot = metrics["dot"]
                    trial = dot["benchmark"] | {"length":3}
                    selected = metrics | {"dot":dot | {"benchmark":trial}}
                    results = dot["results"].copy()
                    results[1] = results[1] | {"decimal":"12345"}
                    claim = selected | {"dot":selected["dot"] | {"results":results}}
                self.assertEqual(host.forge_measurements(selected), selected)
                with self.assertRaises(RuntimeError):
                    host.forge_measurements(claim)

    def test_guest_and_stored_evidence_reject_duplicate_check_names(self):
        row = dict(suite="forge", passed=True, checks=dict.fromkeys(host.QA_CHECKS["forge"], True),
                   measurements=measurements(host))
        raw = json.dumps(row).replace('"integer_oracle": true', '"integer_oracle": false, "integer_oracle": true')
        with self.subTest(source="guest"), self.assertRaises(ValueError):
            host.parse_qa("HOMESTEAD_QA " + raw + "\nPower down", 0, "forge")
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "report.json"
            report.write_text(raw)
            with self.subTest(source="disk"), self.assertRaises(ValueError):
                host.read_report(report)

    def test_forge_summary_matches_complete_run_and_rechecks_guest_claims(self):
        with patch.dict("sys.modules", {"homestead": host}):
            summarize = load("summarize")
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp)
            marker = folder / "verified.json"
            report = folder / "report.json"
            identity = dict(profile="core", revision="a"*64, suite="forge")
            pair = {"bzImage": "b"*64, "rootfs.ext2": "c"*64}
            run = dict(identity, runs=1, images=pair)
            row = dict(identity, passed=True, acceleration="hvf", measurements=measurements(host),
                       checks=dict.fromkeys(host.QA_CHECKS["forge"], True))
            report.write_text(json.dumps(row))
            with self.assertRaises(ValueError):
                summarize.summary(folder)
            for change in (dict(runs=2), dict(revision="d"*64), dict(suite="benchmark"),
                           dict(images={"bzImage": "b"*64}), dict(runs=True)):
                marker.write_text(json.dumps(run | change))
                with self.subTest(change=change), self.assertRaises(ValueError):
                    summarize.summary(folder)
            marker.write_text(json.dumps(run))
            for change in (dict(checks={}), dict(checks=row["checks"] | {"integer_oracle": False}),
                           dict(error="numerical_mismatch")):
                report.write_text(json.dumps(row | change))
                with self.assertRaises((ValueError, RuntimeError)):
                    summarize.summary(folder)
            report.write_text(json.dumps(row))
            (folder / "report-2.json").write_text(json.dumps(row))
            with self.assertRaises(ValueError):
                summarize.summary(folder)
            marker.write_text(json.dumps(run | {"runs": 2}))
            summary = summarize.summary(folder)
            self.assertEqual(summary["images"], pair)
            self.assertEqual(summary["dot_results"], 12)
            self.assertEqual(summary["dot_batch_calls"], 2 * 7 * 256)
            self.assertEqual(summary["dot_grouped_ns_per_result"]["median"], 1000/6)
            self.assertEqual([summary[f"dot_grouped_{part}_overhead_ns"]["median"]
                              for part in ("broker", "service", "worker")], [200, 500, 190])

    def test_forge_requires_signed_source_media_correct_result_and_complete_timings(self):
        cmd = host.qemu_command(Path("/vm"), "hvf", suite="forge")
        self.assertIn("file=/vm/native-sdk.ext2,if=virtio,format=raw,readonly=on", cmd)
        self.assertIn("homestead.suite=forge", cmd[cmd.index("-append")+1])
        self.assertEqual(cmd[cmd.index("-nic")+1], "none")
        metrics = measurements(host)
        def parse(values):
            payload = dict(suite="forge",passed=True,error=None,measurements=values,
                           checks=dict.fromkeys(host.QA_CHECKS["forge"], True))
            return host.parse_qa("HOMESTEAD_QA " + json.dumps(payload) + "\nPower down", 0, "forge")
        self.assertEqual(parse(metrics)["measurements"],metrics)
        with patch.dict("sys.modules", {"homestead":host}):
            summarize = load("summarize")
        row = dict(revision="0"*64, acceleration="hvf", measurements=metrics)
        report = summarize.forge_summary([row])
        self.assertEqual(report["overhead_ns"]["median"],190)
        self.assertEqual(report["wall_ratio"]["median"],2.2)
        self.assertEqual(report["grouped_child_ns"]["median"],110)
        self.assertEqual(report["grouped_overhead_ns"]["median"],890)
        self.assertEqual(report["grouped_ns_per_result"]["median"],1000/11)
        self.assertEqual(report["grouped_results_per_second"]["median"],11_000_000)
        self.assertEqual(report["single_results_per_second"]["median"],5_000_000)
        self.assertEqual(report["qualification_results_per_second"]["median"],256_000_000)
        self.assertEqual([report[f"single_{part}_overhead_ns"]["median"]
                          for part in ("broker", "service", "worker")], [65,110,15])
        self.assertEqual([report[f"grouped_{part}_overhead_ns"]["median"]
                          for part in ("broker", "service", "worker")], [200,500,190])
        self.assertEqual((report["batch_calls"],report["calls"]),(1792,11))
        with self.assertRaises(ValueError):
            summarize.forge_summary([row,row | {"acceleration":"tcg"}])
        previous = {k:v for k,v in metrics.items() if k not in ("dot","service_ns","worker_ns")}
        previous["binary_sha256"] = host.FIRST_GMP
        previous["grouped"] = {k:v for k,v in metrics["grouped"].items() if k not in ("worker_ns","service_ns")}
        self.assertEqual(summarize.forge_summary([row | {"measurements":previous}])["calls"],11)
        with self.assertRaises(RuntimeError):
            parse(previous)
        dot = metrics["dot"]
        for change in [dict(result="1"), dict(binary_sha256="f"*64), dict(cancel_us=0),
                       dict(dot=None), dict(dot=dot | {"results":[]}),
                       dict(dot=dot | {"benchmark":dot["benchmark"] | {"errors":False}}),
                       dict(dot=dot | {"benchmark":dot["benchmark"] | {"length":63}}),
                       dict(dot=dot | {"results":[dict(length=True, decimal="0"), *dot["results"][1:]]}),
                       dict(dot=dot | {"results":[dict(length=1, decimal="-0"), *dot["results"][1:]]}),
                       dict(dot=dot | {"grouped":dot["grouped"] | {"direct_ns":301}}),
                       dict(dot=dot | {"grouped":dot["grouped"] | {"count":True}}),
                       dict(dot=dot | {"results":list(reversed(dot["results"]))}),
                       dict(dot=dot | {"binary_sha256":metrics["binary_sha256"]}),
                       dict(dot=dot | {"grouped":metrics["grouped"]}),
                       dict(worker_ns=[10]*11), dict(service_ns=[201]*11),
                       dict(grouped=metrics["grouped"] | {"service_ns":1}),
                       dict(grouped=metrics["grouped"] | {"count":10}),dict(grouped=None),
                       dict(direct_ns=[250]*11),dict(peaks=[1]*10),dict(total_ns=[True]*11),
                       dict(build=None),dict(benchmark=metrics["benchmark"] | {"errors":1}),
                       dict(benchmark=metrics["benchmark"] | {"samples_ns":[1]*6}),
                       dict(benchmark=metrics["benchmark"] | {"iterations":1}),
                       dict(store_bytes=[10,10,10]),dict(secret="never log this")]:
            with self.assertRaises(RuntimeError):
                parse(metrics | change)

    def test_sdk_media_is_read_only_and_requires_guest_rebuild(self):
        cmd = host.qemu_command(Path("/vm"), "hvf", sdk=True)
        self.assertEqual(cmd.count("-drive"), 2)
        self.assertIn("homestead.sdk=1", cmd[cmd.index("-append") + 1])
        self.assertIn("file=/vm/native-sdk.ext2,if=virtio,format=raw,readonly=on", cmd)
        def report(checks):
            return "HOMESTEAD_SMOKE " + json.dumps(dict(
                schema_version=1, passed=True, checks=dict.fromkeys(checks, True))) + "\nPower down"
        expected = host.EXPECTED_SMOKE_CHECKS | host.SDK_CHECKS
        self.assertTrue(host.parse_smoke(report(expected), 0, sdk=True)["passed"])
        with self.assertRaises(RuntimeError):
            host.parse_smoke(report(expected - {"sdk_rebuild"}), 0, sdk=True)
        with self.assertRaises(RuntimeError):
            host.parse_smoke(report(expected), 0)

    def test_recovery_uses_only_private_overlay_and_checks_phase(self):
        for phase in (1, 2, 3):
            cmd = host.qemu_command(Path("/vm"), "hvf", cycle=phase)
            self.assertEqual(cmd[cmd.index("-drive") + 1], "file=/vm/cycle.qcow2,if=virtio,format=qcow2")
            self.assertEqual(cmd[cmd.index("-nic") + 1], "none")
            line = cmd[cmd.index("-append") + 1]
            self.assertIn(f"homestead.cycle={phase}", line)
            self.assertEqual("homestead.recovery=safe" in line, phase == 3)
            report = "HOMESTEAD_CYCLE " + json.dumps(dict(
                phase=str(phase), passed=True, error=None)) + "\nPower down"
            self.assertTrue(host.parse_cycle(report, 0, phase)["passed"])
            for invalid, code, wrong in [(report, 1, phase), (report, 0, phase + 1),
                                         (report + report, 0, phase), (report[:-10], 0, phase)]:
                with self.assertRaises(RuntimeError):
                    host.parse_cycle(invalid, code, wrong)

    def test_core_recovery_requires_state_after_real_guest_restarts(self):
        for index, expected in enumerate(("sealed", "reopened_interrupted", "repaired_damaged_restored"), 1):
            fields = dict(phase=str(index), passed=True, error=None)
            def report(**extra):
                return "HOMESTEAD_CYCLE " + json.dumps({**fields,**extra}) + "\nPower down"
            with self.assertRaises(RuntimeError):
                host.parse_cycle(report(), 0, index, encrypted=True)
            cmd = host.qemu_command(Path("/vm"), "hvf", cycle=index, encrypted=True)
            self.assertIn("homestead.encrypted-cycle=1", cmd[cmd.index("-append")+1])
            self.assertEqual(host.parse_cycle(report(workspace=expected),0,index,True)["workspace"], expected)
            for wrong in (True, "unknown", None, "rejected_damaged_restored"):
                with self.assertRaises(RuntimeError):
                    host.parse_cycle(report(workspace=wrong),0,index,True)
        with self.assertRaises(ValueError):
            host.qemu_command(Path("/vm"), "hvf", encrypted=True)
        with self.assertRaisesRegex(RuntimeError, "checkpoint_failed.*cycle_marker"):
            host.parse_cycle("CORE_ERROR checkpoint_failed\n" + report(
                passed=False,error="cycle_marker"),0,3,True)

    def test_guest_errors_keep_every_diagnostic_code_without_raw_serial_data(self):
        codes = ["audit_chain", "invalid_signature", "permission", "provider", "incomplete", "quota"]
        serial = "private-detail\n" + "".join(f"CORE_ERROR {name}\n" for name in codes)
        for parse, marker, args in [(host.parse_qa, "HOMESTEAD_QA ", (0, "security")),
                                     (host.parse_smoke, "HOMESTEAD_SMOKE ", (0,))]:
            with self.assertRaises(RuntimeError) as exc:
                parse(serial + marker + '{"passed":false,"checks":{}}\nPower down', *args)
            for name in codes:
                self.assertIn(name, str(exc.exception))
            self.assertNotIn("private-detail", str(exc.exception))

    def test_benchmark_requires_complete_positive_samples(self):
        data = dict(native=True, collector_bytes=100, multi_user_us=123, idle_used_kib=456,
                    root_used_kib=999, idle_busy_pct=0.0, default_us=[17]*11, no_tools_us=[7]*11,
                    diagnostics_us=[25]*11)
        def result(fields):
            return "HOMESTEAD_BENCH " + json.dumps(fields) + "\nPower down"
        self.assertEqual(host.parse_benchmark(result(data), 0), data)
        measured = dict(capabilities_us=[21]*11, homestead_bytes=10000)
        self.assertEqual(host.parse_benchmark(result(data | measured), 0), data | measured)
        for bad in [dict(capabilities_us=[0]*11), dict(homestead_bytes=False),
                    dict(capabilities_us=[9]*10)]:
            with self.assertRaises(RuntimeError):
                host.parse_benchmark(result(data | measured | bad), 0)
        for update in [dict(idle_busy_pct=101), dict(default_us=[10]), dict(native=1),
                       dict(root_used_kib=-1), dict(no_tools_us=[False]*11),
                       dict(sample_ticks=0), dict(sample_ticks=2000, busy_ticks=100),
                       dict(core_main_pid=15), dict(core_main_pid=False)]:
            with self.assertRaises(RuntimeError):
                host.parse_benchmark(result(data | update), 0)
        for output in [result(data)*2, result(data).replace("Power down", "")]:
            with self.assertRaises(RuntimeError):
                host.parse_benchmark(output, 0)

    def test_pristine_ext4_accounting_deducts_filesystem_overhead(self):
        with tempfile.TemporaryDirectory() as tmp:
            image = Path(tmp) / "root.ext2"
            image.write_bytes(bytes(40960))
            values = "Block count: 10\nBlock size: 4096\nOverhead clusters: 2\nFree blocks: 5\n"
            with patch.object(builder.subprocess, "check_output", return_value=values):
                self.assertEqual(builder.footprint(image), dict(image_bytes=40960, allocated_bytes=20480,
                    filesystem_overhead_bytes=8192, installed_bytes=12288))

    def test_python_free_scan_blocks_launchers_links_and_elf_dependencies(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            app = root / "usr/bin/app"
            app.parent.mkdir(parents=True)
            app.write_bytes(b"\x7fELF")
            with patch.object(builder.subprocess, "check_output", return_value=b"libc.so"):
                self.assertEqual(builder.validate_minimal(root), 1)
                for name, data in [("foo.py", b""), ("tool", b"#!/usr/bin/env python3\n"),
                                   ("libpython3.13.so", b"")]:
                    p = app.with_name(name)
                    p.write_bytes(data)
                    with self.assertRaises(ValueError):
                        builder.validate_minimal(root)
                    p.unlink()
                app.with_name("link").symlink_to("python3")
                with self.assertRaises(ValueError):
                    builder.validate_minimal(root)
                app.with_name("link").unlink()
                script = root / "opt/custom"
                script.parent.mkdir()
                script.write_bytes(b"#!/usr/bin/env python3\n")
                script.chmod(0o755)
                with self.assertRaises(ValueError):
                    builder.validate_minimal(root)
                script.unlink()
                for name in ("homestead-qa-provider", "homestead-local", "provider.token",
                             "provider.crt", "covenant.pub", "pilot.json", "homestead-security-local",
                             "advisor.json", "storage.json","covenant-media.pub","covenant-owner.pub",
                             "COVENANT.MAN", "COVENANT.SIG", "homestead-resident",
                             "homestead-llama-server", "homestead-models", "homestead-model.gguf"):
                    item = app.with_name(name)
                    item.touch()
                    with self.assertRaises(ValueError):
                        builder.validate_minimal(root)
                    item.unlink()
            with patch.object(builder.subprocess, "check_output", return_value=b"libpython3.so"):
                with self.assertRaises(ValueError):
                    builder.validate_minimal(root)

    def test_export_uses_matching_pristine_images_and_never_overwrites(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp) / "repo"
            artifacts = root / ".artifacts"
            data = {"bzImage": b"kernel", "rootfs.ext2": b"pristine"}
            prepared = dict(profile="core", revision="a"*64,
                            images={name:hashlib.sha256(value).hexdigest() for name,value in data.items()})
            args = SimpleNamespace(boot_id="003", profile="core")
            for index, (suite,runs) in enumerate([("smoke",1), ("cycle",3), ("benchmark",3)]):
                with self.assertRaises(ValueError):
                    host.evidence(artifacts,prepared)
                marker = artifacts / ("vm-" + str(index)) / "verified.json"
                marker.parent.mkdir(parents=True)
                marker.write_text(json.dumps(dict(prepared, suite=suite, runs=runs)))
                with self.assertRaises(ValueError):
                    host.evidence(artifacts, prepared)
                for n in range(1, runs + 1):
                    path = marker.with_name("report.json" if n == 1 else f"report-{n}.json")
                    row = dict(profile="core", revision=prepared["revision"], passed=True)
                    if suite == "smoke":
                        row.update(checks=dict.fromkeys(host.MINIMAL_CHECKS, True), validated_inventories=3)
                    elif suite == "cycle":
                        row.update(phase=str(n), error=None)
                        row["workspace"] = ("sealed","reopened_interrupted","repaired_damaged_restored")[n-1]
                    else:
                        row.update(native=True, collector_bytes=1, multi_user_us=1, idle_used_kib=1, root_used_kib=1,
                                   idle_busy_pct=0, default_us=[1]*11, diagnostics_us=[1]*11, no_tools_us=[1]*11,
                                   capabilities_us=[1]*11, homestead_bytes=1024, core_main_pid=0,
                                   sample_ticks=6000, busy_ticks=0, manager_bytes=128, running_services=7)
                    path.write_text(json.dumps(row))
            # Core may never silently fall back to the old three-suite gate.
            for record in (prepared, dict(prepared, security_gates=False)):
                with self.assertRaisesRegex(ValueError, "Core export"):
                    host.evidence(artifacts,record)
            # The independent engineering profile keeps its own checks.
            prepared["profile"] = args.profile = "engineering"
            for file in artifacts.glob("vm-*/*.json"):
                fields = json.loads(file.read_text())
                fields["profile"] = "engineering"
                if "checks" in fields:
                    fields["checks"] = dict.fromkeys(host.EXPECTED_SMOKE_CHECKS, True)
                file.write_text(json.dumps(fields))
            row["profile"] = "engineering"
            host.evidence(artifacts,prepared)
            path.write_text(json.dumps(dict(row, native=False)))
            with self.assertRaises(ValueError):
                host.evidence(artifacts, prepared)
            path.write_text(json.dumps(row))
            with self.assertRaises(ValueError):
                host.evidence(artifacts,dict(prepared,images={"bzImage":"changed"}))
            def copy(_args, source, directory, expected):
                self.assertEqual(expected,set(data))
                for name, payload in data.items():
                    (directory/name).write_bytes(payload)
            with patch.object(host, "ROOT", root), patch.object(host, "remote", return_value=prepared), \
                    patch.object(host, "transfer_images", side_effect=copy), patch("builtins.print"):
                host.export_installation(args,prepared["revision"])
                with self.assertRaises(ValueError):
                    host.export_installation(args,prepared["revision"])
            self.assertEqual((root.parent / "boot-003/rootfs.ext2").read_bytes(), b"pristine")

    def test_export_exclusive_even_if_empty_directory_appears(self):
        with tempfile.TemporaryDirectory() as tmp:
            stage, existing = Path(tmp) / "new", Path(tmp) / "old"
            stage.mkdir()
            existing.mkdir()
            inode = existing.stat().st_ino
            with self.assertRaises(FileExistsError):
                host.publish_directory(stage, existing)
            self.assertEqual(existing.stat().st_ino, inode)
            self.assertTrue(stage.is_dir())

    def test_sparse_export_preserves_data_length_and_checksum(self):
        data = b"kernel" + bytes(2 * 1024 * 1024) + b"filesystem" + bytes(1024 * 1024)
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "image"
            actual = host.sparse_export(io.BytesIO(data), path)
            self.assertEqual(actual, hashlib.sha256(data).hexdigest())
            self.assertEqual(path.read_bytes(), data)

    def test_context_selection_does_not_change_host_default(self):
        self.assertEqual(host.docker_command(SimpleNamespace(docker_context="desktop-linux")),
                         ["docker", "--context", "desktop-linux"])
        self.assertEqual(host.docker_command(SimpleNamespace(docker_context=None)), ["docker"])

    def test_disposable_release_is_bound_to_run_and_revision(self):
        with tempfile.TemporaryDirectory() as tmp:
            state = Path(tmp)
            run = state / "test-images" / "1234567890123456789"
            run.mkdir(parents=True)
            (run / "revision").write_text("b" * 64)
            (run / "rootfs.ext2").touch()
            for name, digest in [(run.name, "a" * 64), ("../", "b" * 64)]:
                with self.assertRaises(ValueError):
                    builder.release_image(state, name, digest)
            (run / "unexpected").touch()
            with self.assertRaises(ValueError):
                builder.release_image(state, run.name, "b" * 64)
            self.assertTrue((run / "rootfs.ext2").exists())
            (run / "unexpected").unlink()
            builder.release_image(state, run.name, "b" * 64)
            self.assertFalse(run.exists())

    def source_archive(self, root, entries):
        archive = root / "source.tar"
        with tarfile.open(archive, "w") as tar:
            for name, link in entries:
                info = tarfile.TarInfo(name)
                if link is not None:
                    info.type = tarfile.SYMTYPE
                    info.linkname = link
                    tar.addfile(info)
                else:
                    info.size = 4
                    info.mode = 0o644
                    tar.addfile(info, io.BytesIO(b"data"))
        return archive

    def test_source_bootstrap_preserves_target_links_without_following_them(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            archive = self.source_archive(root, [("source/config", None), ("source/skeleton/link", "/etc/target-only")])
            with tarfile.open(archive, "a") as tar:
                for _ in range(2):
                    info = tarfile.TarInfo("source")
                    info.type = tarfile.DIRTYPE
                    tar.addfile(info)
            builder.extract_source(archive, root, "source")
            self.assertEqual((root / "source/config").read_bytes(), b"data")
            self.assertEqual(str((root / "source/skeleton/link").readlink()), "/etc/target-only")
            with self.assertRaises(ValueError):
                builder.extract_source(archive, root, "source")

    def test_source_bootstrap_rejects_link_traversal_and_path_traversal(self):
        for entries in ([("source/../escape", None)], [("source/link", "/outside"), ("source/link/file", None)]):
            with self.subTest(entries=entries), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                archive = self.source_archive(root, entries)
                with self.assertRaises(ValueError):
                    builder.extract_source(archive, root, "source")
                self.assertFalse((root / "source").exists())


if __name__ == "__main__":
    unittest.main()
