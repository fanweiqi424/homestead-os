"""Host-only boundary checks for examples and shared owner interfaces."""
import json
from pathlib import Path
import unittest

try:
    from jsonschema import Draft202012Validator
except ImportError:
    Draft202012Validator = None

ROOT = Path(__file__).resolve().parents[1]
PIN = "a" * 64


@unittest.skipIf(Draft202012Validator is None, "host-only JSON Schema validation")
class SecurityContracts(unittest.TestCase):
    @staticmethod
    def validator(name):
        schema = json.loads((ROOT / "schemas" / (name + "-v1.json")).read_bytes())
        Draft202012Validator.check_schema(schema)
        return Draft202012Validator(schema)

    def test_explicit_resize_and_no_owner_key_in_records(self):
        validator = self.validator("security")
        limits = dict(schema=1, human_mib=96, pilot_mib=16, exchange_mib=16)
        edit = dict(expected=PIN, allocation=limits, approve_human_reduction=True)
        for valid in (limits, edit, dict(expected=PIN, allocation=limits), dict(schema=1,blocked=[PIN])):
            validator.validate(valid)
        for invalid in (dict(edit, key="secret"), dict(edit, approve_human_reduction=1),
                        dict(edit, allocation=dict(limits, human_mib=0)), dict(edit, expected=PIN.upper()),
                        dict(edit, expected=None), dict(limits, exchange_mib=-1), dict(schema=1, blocked=["*"])):
            self.assertFalse(validator.is_valid(invalid))

    def test_model_and_advisor_do_not_share_authorization(self):
        local = dict(kind="local", model="fixture", runner_sha256=PIN)
        api = dict(kind="api", model="fixture", endpoint="https://local.test/complete")
        policy = dict(schema=1, adapter=local, permissions=dict(read="ask"), max_steps=8, ttl_seconds=60)
        pilot = self.validator("pilot")
        pilot.validate(policy)
        pilot.validate(dict(policy,adapter=api))
        for invalid in (dict(policy,permissions=dict(read="root")),dict(policy,allow_api=True),
                        dict(tool="publish",name="result.txt",sha256=PIN,approved=True)):
            self.assertFalse(pilot.is_valid(invalid))
        security = self.validator("security")
        for valid in (local, dict(level="alert"), dict(level="normal")):
            security.validate(valid)
        for invalid in (policy,api,dict(level="alert",approved=True),dict(level="publish"),
                        dict(level="review",tool="read"),dict(local,endpoint=api["endpoint"])):
            self.assertFalse(security.is_valid(invalid))

    def test_assessment_projects_only_counts_and_has_no_actions(self):
        validator = self.validator("security")
        signals = dict(firewall_ok=True, policy_ok=True, recent_failures=0,
                       content_denials=1, revocations=0, workspace_locked=False)
        report = dict(signals=signals, minimum="review", advisor="evaluated",
                      suggestion="normal", level="review", actions=[])
        validator.validate(report)
        validator.validate(dict(report,advisor="disabled",suggestion=None))
        for invalid in (dict(report,actions=["write"]), dict(report,signals=dict(signals,goal="abc")),
                        dict(report,signals=dict(signals,revocations=257)), dict(report,level="normal"),
                        dict(report,advisor="rejected")):
            self.assertFalse(validator.is_valid(invalid))
