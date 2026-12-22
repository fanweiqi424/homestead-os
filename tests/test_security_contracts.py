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
RECIPES = json.loads((ROOT / "native/package/homestead-core/src/src/forge/recipe.json").read_bytes())["recipes"]


@unittest.skipIf(Draft202012Validator is None, "host-only JSON Schema validation")
class SecurityContracts(unittest.TestCase):
    def test_pilot_can_select_reads_and_exact_arithmetic_only(self):
        pilot = self.validator("pilot")
        generation = "1"*19
        read = dict(tool="forge_discover",query="math.binomial")
        one = dict(n=1024,k=512)
        run = dict(tool="forge_binomial",generation=generation,inputs=[one])
        pilot.validate(read)
        pilot.validate(run)
        pilot.validate(run | {"inputs":[one]*16})
        pilot.validate(dict(schema=1,project="p",goal="choose",tools=["forge_discover","forge_binomial"]))
        for invalid in (read | {"query":".."}, read | {"query":"abc\n"},
                        run | {"generation":"latest"}, run | {"inputs":[]}, run | {"inputs":[one]*17},
                        run | {"inputs":[one | {"n":4097}]}, run | {"inputs":[one | {"n":True}]},
                        run | {"inputs":[one | {"approved":True}]},run | {"inputs":[one | {"k":-1}]},
                        run | {"path":"gcc"}, run | {"approved":True},
                        dict(tool="forge_integrate"), dict(tool="forge_cancel")):
            self.assertFalse(pilot.is_valid(invalid))

    def test_dot_vectors_and_approvals_are_separate_from_binomial(self):
        pilot = self.validator("pilot")
        vector = dict(x=[-32768,0,32767], y=[2,1,-1])
        call = dict(tool="forge_dot", generation="1"*19,inputs=[vector])
        pilot.validate(call)
        pilot.validate(call | {"inputs":[dict(x=[0]*256,y=[1]*256)]*16})
        for bad in ([],[vector]*17,[dict(n=2,k=1)], [dict(x=[],y=[])],
                    [vector | {"x":[1]*257}], [vector | {"x":[-32769]}],
                    [vector | {"y":[32768]}], [vector | {"x":[1.5]}], [vector | {"owner":True}]):
            self.assertFalse(pilot.is_valid(call | {"inputs":bad}))
        self.assertFalse(pilot.is_valid(call | {"tool":"forge_binomial"}))
        self.assertFalse(pilot.is_valid(call | {"command":"ddot"}))
        contract = self.validator("forge")
        self.assertCountEqual(contract.schema["$defs"]["component"]["enum"], [p["component"] for p in RECIPES])
        for pin in RECIPES:
            approval = {k: pin[k] for k in ("component", "archive_sha256", "license")}
            action = dict(op="acquire", **approval)
            contract.validate(dict(schema=1,action=action))
            for other in RECIPES:
                if other != pin:
                    self.assertFalse(contract.is_valid(dict(schema=1,action=action | {"component":other["component"]})))

    def test_forge_owner_requests_and_non_delegable_publication(self):
        contract = self.validator("forge")
        recipe = next(p for p in RECIPES if p["tool"] == "forge_binomial")
        approve = {k:recipe[k] for k in ("component", "archive_sha256", "license")}
        limits = dict(cpu_percent=25, memory_mib=256, reserve_mib=512, tasks=16, runtime_seconds=60)
        apply = dict(op="integrate", component=recipe["component"], plan_sha256=PIN, job=PIN, limits=limits)
        valid = [dict(op="discover", query="GMP"), dict(op="plan", component=recipe["component"]),
                 dict(op="acquire", **approve), apply, dict(op="cancel",job=PIN),dict(op="status"),
                 dict(op="rollback",generation="1"*19)]
        for action in valid:
            contract.validate(dict(schema=1,action=action))
            self.assertFalse(contract.is_valid(dict(schema=1,action=action | {"approved":True})))
        for bad in [apply | {"job":".."}, apply | {"component":"firmware@1.2.3"},
                    apply | {"limits":limits | {"memory_mib":513}},
                    apply | {"limits":limits | {"render":{}}},
                    dict(op="acquire", **(approve | {"license":"unreviewed"})),
                    dict(op="discover", query="../"),dict(op="discover",query="a ")]:
            self.assertFalse(contract.is_valid(dict(schema=1,action=bad)))
        pilot = self.validator("pilot")
        for action in valid:
            self.assertFalse(pilot.is_valid({"tool":"forge","action":action}))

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

    def test_bounded_storage_settings(self):
        validator = self.validator("security")
        config = dict(schema=1, reserve_mib=768, max_volume_mib=4096,
                      checkpoint_mib=2048, checkpoints=4, retained=2)
        validator.validate(config)
        for key, invalid in (("reserve_mib", 0), ("max_volume_mib", 1), ("checkpoint_mib", -1),
                             ("checkpoints", 0), ("retained", 0), ("retained", True),
                             ("device", "/dev/vda")):
            self.assertFalse(validator.is_valid(dict(config, **{key: invalid})))

    def test_mass_storage_requires_pinned_manifest_and_independent_grant(self):
        policy = dict(schema=1, adapter=dict(kind="local", model="test", runner_sha256=PIN),
                      permissions={}, max_steps=8, ttl_seconds=120)
        media = dict(manifest_sha256=PIN, minimum_generation=3)
        pilot = self.validator("pilot")
        pilot.validate(dict(policy, covenant=media))
        for change in ({"mount":"/tmp"}, {"key":"x"}, {"minimum_generation":0},
                       {"manifest_sha256":None}, {"owner_approved":True}):
            self.assertFalse(pilot.is_valid(dict(policy, covenant=dict(media, **change))))
        manifest = dict(domain="homestead.covenant.media.v1", generation=3, identity=PIN)
        pilot.validate(manifest)
        for change in ({"private_key":"x"}, {"generation":0}, {"domain":"owner"}, {"tools":["write"]}):
            self.assertFalse(pilot.is_valid(dict(manifest, **change)))

    def test_owner_challenge_has_a_distinct_domain_and_all_task_bindings(self):
        pilot = self.validator("pilot")
        challenge = dict(domain="homestead.covenant.owner.v1", nonce=PIN, session="1"*64,
                         task_id="2"*64, task_sha256="3"*64, policy_sha256="4"*64,
                         manifest_sha256="5"*64, generation=4, owner_sha256="6"*64,
                         deadline_ms=60000)
        self.assertTrue(pilot.is_valid(challenge))
        for field in challenge:
            self.assertFalse(pilot.is_valid({k:v for k,v in challenge.items() if k != field}))
        for change in ({"domain":"homestead.covenant.media.v1"}, {"private_key":"x"},
                       {"approved":True}, {"deadline_ms":0}, {"generation":0},
                       {"nonce":"short"}, {"owner_sha256":None}, {"deadline_ms":2**64}):
            self.assertFalse(pilot.is_valid(dict(challenge, **change)))

    def test_resource_limits_are_owner_values_and_render_access_needs_consent(self):
        pilot = self.validator("pilot")
        limits = dict(cpu_percent=25, memory_mib=256, reserve_mib=384, tasks=12,
                      runtime_seconds=60, render=dict(minor=128, fingerprint=PIN))
        config = dict(schema=1, adapter=dict(kind="resident", model="qa", runner_sha256=PIN),
                      permissions=dict(read="ask"), max_steps=5, ttl_seconds=180, resources=limits)
        pilot.validate(config)
        task = dict(schema=1,project="qa",tools=["read"],goal="work",allow_accelerator=True)
        pilot.validate(task)
        for k,v in (("memory_mib",1),("cpu_percent",101),("tasks",0),("runtime_seconds",3601),
                    ("reserve_mib",0),("render",dict(minor=0,fingerprint=PIN)),("devices","/dev")):
            self.assertFalse(pilot.is_valid(dict(config,resources=dict(limits,**{k:v}))))
        self.assertFalse(pilot.is_valid(dict(task,resources=limits)))

    def test_server_model_and_device_binding(self):
        pilot = self.validator("pilot")
        adapter = dict(kind="llama_cpp", model="local", runner_sha256=PIN,
                       model_sha256="b" * 64, gpu_layers=0)
        policy = dict(schema=1, adapter=adapter, permissions={}, max_steps=4, ttl_seconds=90)
        pilot.validate(policy)
        hw = dict(cpu_percent=25, memory_mib=768, reserve_mib=384, tasks=24,
                  runtime_seconds=60, render=dict(minor=128, fingerprint=PIN))
        offload = dict(adapter, gpu_layers=3)
        pilot.validate(dict(policy, adapter=offload, resources=hw))
        for bad in (dict(policy, adapter=offload), dict(policy, resources=hw),
                    dict(policy, adapter=dict(adapter, model_sha256=PIN.upper())),
                    dict(policy, adapter=dict(adapter, model="--host")),
                    dict(policy, adapter=dict(adapter, endpoint="http://localhost/")),
                    dict(policy, adapter=dict(adapter, args=["--model", "other"]))):
            self.assertFalse(pilot.is_valid(bad))
        self.assertFalse(self.validator("security").is_valid(adapter))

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
