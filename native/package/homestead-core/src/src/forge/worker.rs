//! The only compiler and upstream exec sites. Both require a non-root
//! service, enforced cgroups, seccomp and an isolated, size-limited tmpfs.
use super::*;
use crate::store;
use homestead_core::{
    authority::{self, Binomial},
    resources::Plan as Limits,
};
use std::{
    io::Write,
    path::Path,
    process::{self, Command, Stdio},
    time::Instant,
};

const PROGRAM: &str = "/run/forge-program";
const SAMPLES: usize = 7;
const REPEATS: u16 = 256;
const CASES: [(u16, u16); 6] = [
    (0, 0),
    (5, 2),
    (100, 50),
    (512, 256),
    (4096, 2048),
    (4096, 4096),
];
const CENTRAL: &str = "472553303154964924989004370051186389478210715642481882577328859153566070336566100844650299634054239969857431328433974960326174706663509667348266572071494";

fn isolated() -> Result<()> {
    authority::sandbox_user().map_err(|_| "forge_isolation")?;
    let plan = Limits::enforced().map_err(|_| "limits_unenforced")?;
    if plan.render.is_some()
        || fs::read_dir("/srv").is_ok()
        || fs::read_dir("/var/lib/homestead-security").is_ok()
        || unsafe { libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0) } >= 0
        || unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) } >= 0
    {
        return fail("forge_isolation");
    }
    // SAFETY: statfs initializes the structure on success.
    let mut stat = std::mem::MaybeUninit::uninit();
    if unsafe { libc::statfs(c"/run".as_ptr(), stat.as_mut_ptr()) } != 0 {
        return fail("forge_scratch");
    }
    let stat = unsafe { stat.assume_init() };
    if stat.f_type != libc::TMPFS_MAGIC
        || stat.f_blocks.saturating_mul(stat.f_bsize as u64) > 16 << 20
        || stat.f_files > 512
    {
        return fail("forge_scratch");
    }
    Ok(())
}

fn compile(pin: &Recipe) -> Result<()> {
    // No untrusted options, environment, makefile, build script, include
    // path or shell. All three inputs and the SDK are read-only bindings.
    let status = Command::new("/run/inputs/sdk/bin/gcc")
        .current_dir("/run/inputs/share/forge/gmp/mini-gmp")
        .env_clear()
        .env("PATH", "/run/inputs/sdk/bin:/usr/bin:/bin")
        .env("LANG", "C")
        .env("TMPDIR", "/run")
        .args(&pin.flags)
        .args(["mini-gmp.c", "binomial.c", "-o", PROGRAM])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| "forge_compile")?;
    if !status.success() {
        return fail("forge_compile");
    }
    let binary = read_file(Path::new(PROGRAM), 131072)?;
    pin.verify_binary(&binary)?;
    // Fixed 8-byte little-endian peak followed by one bounded ELF.
    let mut out = std::io::stdout().lock();
    out.write_all(&Limits::peak_bytes()?.to_le_bytes())?;
    out.write_all(&binary)?;
    Ok(())
}

fn prepare(pin: &Recipe, binary: &[u8]) -> Result<()> {
    pin.verify_binary(binary)?;
    store::write_new(Path::new(PROGRAM), binary, 0o500).map_err(|_| "forge_scratch".into())
}
fn decimals(out: &[u8], expected: usize) -> Result<Vec<String>> {
    let body = out.strip_suffix(b"\n").ok_or("forge_execution")?;
    let mut values = Vec::with_capacity(expected);
    for line in body.split(|&c| c == b'\n') {
        if values.len() >= expected
            || !(1..=1234).contains(&line.len())
            || line[0] == b'0'
            || !line.iter().all(u8::is_ascii_digit)
        {
            return fail("invalid_decimal");
        }
        values.push(std::str::from_utf8(line)?.to_owned());
    }
    if values.len() != expected {
        return fail("result_count");
    }
    Ok(values)
}

// One pinned child for the complete, already-authorized request. Preserve
// order and multiplicity, including repeated pairs. Discard partial output.
fn calculate(inputs: &[Binomial], count: u16) -> Result<Vec<String>> {
    if !(1..=16).contains(&inputs.len())
        || inputs.iter().any(|p| p.n > 4096 || p.k > p.n)
        || !(1..=REPEATS).contains(&count)
        || (inputs.len() != 1 && count != 1)
    {
        return fail("invalid_arguments");
    }
    let mut cmd = Command::new(PROGRAM);
    for p in inputs {
        cmd.arg(p.n.to_string()).arg(p.k.to_string());
    }
    let out = cmd
        .env_clear()
        .arg(count.to_string())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    if !out.status.success() {
        return fail("forge_execution");
    }
    decimals(&out.stdout, inputs.len())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Trial {
    values: Vec<String>,
    timed: Vec<String>,
    samples_ns: Vec<u64>,
    peak_bytes: u64,
}
fn test(pin: &Recipe) -> Result<()> {
    prepare(pin, &private::stdin(pin.binary_bytes)?)?;
    let values = calculate(&CASES.map(|(n, k)| Binomial { n, k }), 1)?;
    let mut samples_ns = Vec::new();
    let mut timed = Vec::new();
    for i in 0..=SAMPLES {
        let start = Instant::now();
        timed.extend(calculate(&[Binomial { n: 512, k: 256 }], REPEATS)?);
        if i > 0 {
            samples_ns.push(start.elapsed().as_nanos() as u64);
        }
    }
    let trial = Trial {
        values,
        timed,
        samples_ns,
        peak_bytes: Limits::peak_bytes()?,
    };
    serde_json::to_writer(std::io::stdout(), &trial)?;
    Ok(())
}

// The controller compares actual decimals to independent math.comb results.
// A worker-provided success flag can never authorize publication.
pub(super) fn validate(data: &[u8], limits: &Limits) -> Result<Value> {
    let t: Trial = serde_json::from_slice(data).map_err(|_| "invalid_trial")?;
    if t.values.len() != CASES.len()
        || t.values[..4] != ["1", "10", "100891344545564193334812497256", CENTRAL]
        || crypto::hash(t.values[4].as_bytes())?
            != "6bba936f90de0c816fb566f06a039d1d0a075d0aec26637dfde8dcfc6d7e8a89"
        || t.values[5] != "1"
        || t.timed.len() != SAMPLES + 1
        || t.timed.iter().any(|v| v != CENTRAL)
    {
        return fail("numerical_mismatch");
    }
    if t.samples_ns.len() != SAMPLES
        || t.samples_ns.iter().any(|&v| v == 0)
        || t.samples_ns
            .iter()
            .try_fold(0u64, |a, b| a.checked_add(*b))
            .is_none_or(|n| n > u64::from(limits.runtime_seconds) * 1_000_000_000)
        || !(1..=(limits.memory_mib << 20)).contains(&t.peak_bytes)
    {
        return fail("benchmark_invalid");
    }
    Ok(
        json!({"cases":CASES.len(),"n":512,"k":256,"iterations":REPEATS,
        "samples_ns":t.samples_ns,"peak_bytes":t.peak_bytes,"errors":0}),
    )
}

fn tool(pin: &Recipe) -> Result<Value> {
    use homestead_core::{authority::Action, content::Request};
    let request: Request = serde_json::from_slice(&private::stdin(131072)?)?;
    request.call.action.validate()?;
    let root = PathBuf::from("/");
    let hw = Hardware::detect(&root)?;
    let ctx = Context::new(root)?;
    match request.call.action {
        Action::ForgeDiscover { query } => ctx.discover(pin, &hw, &query),
        Action::ForgeBinomial { generation, inputs } => {
            pin.screen(&request.rules)?;
            let active = ctx.current(&hw, true)?;
            if active.receipt.generation != generation {
                return fail("stale_generation");
            }
            if active.plan.capabilities.get(&pin.capability) != Some(&pin.component)
                || active.receipt.packages.get(&pin.component) != Some(&pin.approval(&ctx)?.digest)
            {
                return fail("provider_inactive");
            }
            pin.check_source(active.catalogue.package(&pin.source)?, false)?;
            let path = ctx
                .state
                .join("generations")
                .join(&generation)
                .join("tree/bin/gmp-binomial");
            // Execute an exact, private copy. Never follow the mutable current
            // link from a registry lookup to a subsequent exec.
            prepare(pin, &read_file(&path, pin.binary_bytes)?)?;
            let start = Instant::now();
            let values = calculate(&inputs, 1)?;
            let results: Vec<_> = inputs
                .iter()
                .zip(values)
                .map(|(p, decimal)| json!({"n":p.n,"k":p.k,"decimal":decimal}))
                .collect();
            let elapsed_ns = start.elapsed().as_nanos() as u64;
            if ctx.current(&hw, false)?.receipt.generation != generation {
                return fail("stale_generation");
            }
            Ok(json!({"generation":generation,"component":pin.component,
                "results":results,"elapsed_ns":elapsed_ns,"peak_bytes":Limits::peak_bytes()?}))
        }
        _ => fail("invalid_action"),
    }
}

fn dispatch(phase: &str) -> Result<()> {
    isolated()?;
    let pin = Recipe::load()?;
    match phase {
        "build" => compile(&pin),
        "test" => test(&pin),
        "tool" => {
            let result = match tool(&pin) {
                Ok(data) => json!({"ok":true,"data":data}),
                Err(e) => json!({"ok":false,"error":homestead_core::code(e.as_ref())}),
            };
            serde_json::to_writer(std::io::stdout(), &result)?;
            Ok(())
        }
        _ => fail("invalid_worker"),
    }
}
pub fn main(phase: &str) -> ! {
    if let Err(e) = dispatch(phase) {
        process::exit(match homestead_core::code(e.as_ref()).as_str() {
            "limits_unenforced" => 71,
            "forge_isolation" => 81,
            "forge_compile" => 82,
            "forge_binary_pin" => 83,
            "forge_scratch" => 85,
            _ => 84,
        });
    }
    process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cannot_bless_a_worker_claim_or_altered_binary() {
        let limits = Limits {
            cpu_quota: 100,
            memory_mib: 256,
            tasks: 12,
            runtime_seconds: 30,
            render: None,
        };
        assert!(validate(br#"{"passed":true}"#, &limits).is_err());
        let trial = Trial {
            values: vec!["1".into(); 6],
            timed: vec![CENTRAL.into(); 8],
            samples_ns: vec![1; 7],
            peak_bytes: 128,
        };
        assert_eq!(
            validate(&serde_json::to_vec(&trial).unwrap(), &limits)
                .unwrap_err()
                .to_string(),
            "numerical_mismatch"
        );
        let pin = Recipe::load().unwrap();
        assert!(pin
            .verify_binary(&vec![0; pin.binary_bytes as usize])
            .is_err());
        assert!(calculate(&[Binomial { n: 4097, k: 2 }], 1).is_err());
        assert!(calculate(&[Binomial { n: 4, k: 5 }], 1).is_err());
    }
    #[test]
    fn child_framing_is_exact_and_ordered() {
        assert_eq!(decimals(b"42\n1\n42\n", 3).unwrap(), ["42", "1", "42"]);
        for bad in ["", "42", "42\n", "00\n1\n", "1\n+2\n", "3\n\n", "1\n2\n3\n"] {
            assert!(decimals(bad.as_bytes(), 2).is_err());
        }
        let valid = Binomial { n: 4096, k: 2048 };
        for batch in [vec![], vec![valid.clone(); 17]] {
            assert!(calculate(&batch, 1).is_err());
        }
        assert!(calculate(&[valid.clone(), valid], 2).is_err());
    }
}
