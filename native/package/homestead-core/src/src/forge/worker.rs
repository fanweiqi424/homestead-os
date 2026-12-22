//! The only compiler and upstream exec sites. Both require a non-root
//! service, enforced cgroups, seccomp and an isolated, size-limited tmpfs.
use super::*;
use crate::store;
use homestead_core::{authority, resources::Plan as Limits};
use std::{
    io::Write,
    path::Path,
    process::{self, Command, Stdio},
    time::Instant,
};

const PROGRAM: &str = "/run/forge-program";
const SAMPLES: usize = 7;
const REPEATS: u16 = 256;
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
    // path or shell. The recipe inputs and the SDK are read-only bindings.
    let status = Command::new("/run/inputs/sdk/bin/gcc")
        .current_dir(
            Path::new("/run/inputs")
                .join(pin.prefix())
                .join(&pin.directory),
        )
        .env_clear()
        .env("PATH", "/run/inputs/sdk/bin:/usr/bin:/bin")
        .env("LANG", "C")
        .env("TMPDIR", "/run")
        .args(&pin.flags)
        .args(&pin.units)
        .args(["-o", PROGRAM])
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
fn decimals(out: &[u8], expected: usize, tool: Tool) -> Result<Vec<String>> {
    let body = out.strip_suffix(b"\n").ok_or("forge_execution")?;
    let mut values = Vec::with_capacity(expected);
    for line in body.split(|&c| c == b'\n') {
        let text = std::str::from_utf8(line)?;
        let valid = match tool {
            Tool::ForgeBinomial => {
                (1..=1234).contains(&line.len())
                    && line[0] != b'0'
                    && line.iter().all(u8::is_ascii_digit)
            }
            Tool::ForgeDot => text
                .parse::<i64>()
                .is_ok_and(|n| n.unsigned_abs() <= (1u64 << 38) && n.to_string() == text),
            _ => false,
        };
        if !valid || values.len() >= expected {
            return fail("invalid_decimal");
        }
        values.push(text.to_owned());
    }
    if values.len() != expected {
        return fail("result_count");
    }
    Ok(values)
}

// One pinned child for the complete authorized request. Preserve order and
// multiplicity, including repeated operands. Discard all partial output.
fn calculate(pin: &Recipe, inputs: &[Input], count: u16) -> Result<Vec<String>> {
    if !(1..=16).contains(&inputs.len())
        || inputs.iter().any(|p| !p.valid(pin.tool))
        || !(1..=REPEATS).contains(&count)
        || (inputs.len() != 1 && count != 1)
    {
        return fail("invalid_arguments");
    }
    let mut cmd = Command::new(PROGRAM);
    for item in inputs {
        match item {
            Input::Binomial(p) => {
                cmd.arg(p.n.to_string()).arg(p.k.to_string());
            }
            Input::Dot(p) => {
                cmd.arg(p.x.len().to_string());
                cmd.args(p.x.iter().chain(&p.y).map(i16::to_string));
            }
        }
    }
    let mut child = cmd
        .env_clear()
        .arg(count.to_string())
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()?;
    let out = private::limited(
        child.stdout.take().ok_or("forge_execution")?,
        inputs.len() as u64 * 1235,
    );
    if out.is_err() {
        let _ = child.kill();
    }
    if !child.wait()?.success() {
        return fail("forge_execution");
    }
    decimals(&out?, inputs.len(), pin.tool)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Trial {
    values: Vec<String>,
    timed: Vec<String>,
    samples_ns: Vec<u64>,
    peak_bytes: u64,
}
fn test(pin: &Recipe, binary: &[u8]) -> Result<()> {
    prepare(pin, binary)?;
    let inputs: Vec<_> = pin.cases.iter().map(|c| c.input.clone()).collect();
    let values = calculate(pin, &inputs, 1)?;
    let mut samples_ns = Vec::new();
    let mut timed = Vec::new();
    for i in 0..=SAMPLES {
        let start = Instant::now();
        timed.extend(calculate(
            pin,
            std::slice::from_ref(&inputs[pin.benchmark]),
            REPEATS,
        )?);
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

// Compare every value, including warm-up and repeats, with independent
// references carried by the review. A worker success flag is never enough.
pub(super) fn validate(pin: &Recipe, data: &[u8], limits: &Limits) -> Result<Value> {
    let t: Trial = serde_json::from_slice(data).map_err(|_| "invalid_trial")?;
    let case = &pin.cases[pin.benchmark];
    if t.values.len() != pin.cases.len()
        || t.values
            .iter()
            .zip(&pin.cases)
            .any(|(v, c)| v != &c.expected)
        || t.timed.len() != SAMPLES + 1
        || t.timed.iter().any(|v| v != &case.expected)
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
    let mut report = json!({"cases":pin.cases.len(),"iterations":REPEATS,
        "samples_ns":t.samples_ns,"peak_bytes":t.peak_bytes,"errors":0});
    match &case.input {
        Input::Binomial(p) => {
            report["n"] = json!(p.n);
            report["k"] = json!(p.k);
        }
        Input::Dot(p) => report["length"] = json!(p.x.len()),
    }
    Ok(report)
}

fn tool(pins: &[Recipe]) -> Result<Value> {
    use homestead_core::{authority::Action, content::Request};
    let started = Instant::now();
    let request: Request = serde_json::from_slice(&private::stdin(131072)?)?;
    request.call.action.validate()?;
    let root = PathBuf::from("/");
    let hw = Hardware::detect(&root)?;
    let ctx = Context::new(root)?;
    let tool = request.call.action.tool().ok_or("invalid_action")?;
    let (generation, inputs): (String, Vec<Input>) = match request.call.action {
        Action::ForgeDiscover { query } => return ctx.discover(pins, &hw, &query),
        Action::ForgeBinomial { generation, inputs } => (
            generation,
            inputs.into_iter().map(Input::Binomial).collect(),
        ),
        Action::ForgeDot { generation, inputs } => {
            (generation, inputs.into_iter().map(Input::Dot).collect())
        }
        _ => return fail("invalid_action"),
    };
    let active = ctx.current(&hw, true)?;
    if active.receipt.generation != generation {
        return fail("stale_generation");
    }
    let mut providers = pins.iter().filter(|p| {
        p.tool == tool && active.plan.capabilities.get(&p.capability) == Some(&p.component)
    });
    let pin = providers.next().ok_or("provider_inactive")?;
    if providers.next().is_some()
        || active.receipt.packages.get(&pin.component) != Some(&pin.approval(&ctx)?.digest)
    {
        return fail("provider_inactive");
    }
    pin.screen(&request.rules)?;
    pin.check_source(active.catalogue.package(&pin.source)?, false)?;
    // Execute a private verified copy from this generation, never the mutable current link.
    let path = ctx
        .state
        .join("generations")
        .join(&generation)
        .join("tree")
        .join(pin.executable()?);
    prepare(pin, &read_file(&path, pin.binary_bytes)?)?;
    let start = Instant::now();
    let values = calculate(pin, &inputs, 1)?;
    let results: Vec<_> = inputs
        .iter()
        .zip(values)
        .map(|(item, decimal)| match item {
            Input::Binomial(p) => json!({"n":p.n,"k":p.k,"decimal":decimal}),
            Input::Dot(p) => json!({"length":p.x.len(),"decimal":decimal}),
        })
        .collect();
    let elapsed_ns = start.elapsed().as_nanos() as u64;
    if ctx.current(&hw, false)?.receipt.generation != generation {
        return fail("stale_generation");
    }
    Ok(
        json!({"generation":generation,"component":pin.component,"results":results,
        "elapsed_ns":elapsed_ns,"worker_ns":started.elapsed().as_nanos() as u64,
        "peak_bytes":Limits::peak_bytes()?}),
    )
}

fn dispatch(phase: &str) -> Result<()> {
    isolated()?;
    let pins = recipes()?;
    match phase {
        "build" => {
            let component = private::stdin(128)?;
            compile(select(&pins, std::str::from_utf8(&component)?)?)
        }
        "test" => {
            let data = private::stdin(131200)?;
            let mut parts = data.splitn(2, |&b| b == b'\n');
            let component = std::str::from_utf8(parts.next().ok_or("invalid_worker")?)?;
            test(
                select(&pins, component)?,
                parts.next().ok_or("invalid_worker")?,
            )
        }
        "tool" => {
            let result = match tool(&pins) {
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
        for pin in recipes().unwrap() {
            assert!(validate(&pin, br#"{"passed":true}"#, &limits).is_err());
            let mut trial = Trial {
                values: pin.cases.iter().map(|c| c.expected.clone()).collect(),
                timed: vec![pin.cases[pin.benchmark].expected.clone(); SAMPLES + 1],
                samples_ns: vec![1; SAMPLES],
                peak_bytes: 128,
            };
            let check =
                |trial: &Trial| validate(&pin, &serde_json::to_vec(trial).unwrap(), &limits);
            assert!(check(&trial).is_ok());
            trial.timed[0].push('0');
            assert!(check(&trial).is_err());
            trial.timed[0].pop();
            trial.values[0].push('1');
            assert_eq!(check(&trial).unwrap_err().to_string(), "numerical_mismatch");
            assert!(pin
                .verify_binary(&vec![0; pin.binary_bytes as usize])
                .is_err());
            assert!(calculate(&pin, &[], 1).is_err());
            assert!(calculate(&pin, &vec![pin.cases[0].input.clone(); 17], 1).is_err());
            assert!(calculate(&pin, &[Input::Binomial(Binomial { n: 4, k: 5 })], 1).is_err());
        }
    }
    #[test]
    fn child_framing_is_exact_and_ordered() {
        let bin = Tool::ForgeBinomial;
        assert_eq!(decimals(b"42\n1\n42\n", 3, bin).unwrap(), ["42", "1", "42"]);
        for bad in ["", "42", "42\n", "00\n1\n", "1\n+2\n", "3\n\n", "1\n2\n3\n"] {
            assert!(decimals(bad.as_bytes(), 2, bin).is_err());
        }
        let dot = Tool::ForgeDot;
        assert_eq!(
            decimals(b"-2\n0\n274877906944\n", 3, dot).unwrap(),
            ["-2", "0", "274877906944"]
        );
        for bad in [
            "-0",
            "-01",
            "+1",
            "274877906945",
            "-274877906945",
            "1.1",
            "inf",
            "NaN",
        ] {
            assert!(decimals(format!("{bad}\n").as_bytes(), 1, dot).is_err());
        }
    }
}
