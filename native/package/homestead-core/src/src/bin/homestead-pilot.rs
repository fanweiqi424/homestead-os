//! Unprivileged model adapters. They cannot approve or dispatch tools.
#[path = "homestead-pilot/llama.rs"]
mod llama;
use homestead_core::{
    authority::{
        sandbox_user, Action, Adapter, ADVISOR_RUNNER, INSTRUCTION, LOCAL_RUNNER, RESIDENT_RUNNER,
    },
    crypto, fail, private, Result,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    env,
    io::{Read, Seek, Write},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Command, Stdio},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    adapter: Adapter,
    context: Value,
}

fn api_content(bytes: &[u8], expected_model: &str) -> Result<Action> {
    let value: Value = serde_json::from_slice(bytes)?;
    let choices = value["choices"].as_array().ok_or("invalid_response")?;
    if choices.len() != 1
        || value["model"] != expected_model
        || choices[0]["finish_reason"] != "stop"
        || choices[0]["message"]["role"] != "assistant"
        || !choices[0]["message"]["tool_calls"].is_null()
    {
        return fail("invalid_response");
    }
    let content = choices[0]["message"]["content"]
        .as_str()
        .ok_or("invalid_response")?;
    let action: Action = serde_json::from_str(content)?;
    action.validate()?;
    Ok(action)
}

fn api(url: &str, model: &str, ca: Option<&str>, context: &Value) -> Result<()> {
    // systemd creates a per-unit, read-only credential. Pass its path to curl.
    // The header contents never enter argv, env, model context or the journal.
    let dir = env::var_os("CREDENTIALS_DIRECTORY").ok_or("missing_credential")?;
    let file = Path::new(&dir).join("provider");
    let header = private::limited(std::fs::File::open(&file)?, 4096)?;
    let token = header
        .strip_prefix(b"Authorization: Bearer ")
        .ok_or("invalid_credential")?;
    let token = token.strip_suffix(b"\n").unwrap_or(token);
    if token.len() < 16
        || !token
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./+=".contains(b))
    {
        return fail("invalid_credential");
    }
    let request = serde_json::to_vec(&json!({"model":model,"stream":false,
        "messages":[{"role":"system","content":INSTRUCTION},{"role":"user","content":serde_json::to_string(context)?}],
        "response_format":{"type":"json_object"}}))?;
    let mut curl = Command::new("/usr/bin/curl");
    curl.env_clear().arg("-q");
    if let Some(expected) = ca {
        let path = Path::new(&dir).join("authority");
        if crypto::hash(&private::limited(std::fs::File::open(&path)?, 65536)?)? != expected {
            return fail("authority_changed");
        }
        curl.arg("--cacert").arg(path);
    }
    let mut child = curl
        .args([
            "--fail",
            "--silent",
            "--proto",
            "=https",
            "--tlsv1.2",
            "--max-redirs",
            "0",
            "--max-time",
            "45",
            "--connect-timeout",
            "5",
            "--max-filesize",
            "65536",
            "--header",
            "Content-Type: application/json",
            "--header",
        ])
        .arg(format!("@{}", file.to_str().ok_or("credential_path")?))
        .args(["--data-binary", "@-", "--url", url])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    child.stdin.take().ok_or("input")?.write_all(&request)?;
    let output = private::limited(child.stdout.take().ok_or("output")?, 65536)?;
    if !child.wait()?.success() {
        return fail("api_failed");
    }
    let action = api_content(&output, model)?;
    let data = serde_json::to_vec(&action)?;
    if data.windows(token.len()).any(|w| w == token) {
        return fail("credential_echo");
    }
    std::io::stdout().write_all(&data)?;
    Ok(())
}

fn verified(runner: &str, pin: &str, magic: &[u8; 4]) -> Result<std::fs::File> {
    let mut file = private::regular(Path::new(runner), 0, false)?;
    let mut header = [0; 4];
    file.read_exact(&mut header)?;
    if &header != magic {
        return fail("runner_format");
    }
    file.rewind()?;
    if !private::digest(pin) || crypto::hash_copy(&mut file, std::io::sink())?.0 != pin {
        return fail("runner_changed");
    }
    Ok(file)
}
fn runner_command(
    runner: &str,
    file: &std::fs::File,
    stdin: Stdio,
    plan: &homestead_core::resources::Plan,
) -> Command {
    // Use the exact open ELF that was hashed. No shell, inherited credentials
    // or owner-controlled command line reaches the inference process.
    let mut command = Command::new(format!("/proc/self/fd/{}", file.as_raw_fd()));
    command
        .arg0(runner)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", "/tmp")
        .env("OMP_NUM_THREADS", plan.cpu_quota.div_ceil(100).to_string())
        .stdin(stdin)
        .stderr(Stdio::null());
    command
}
fn execute(
    runner: &str,
    pin: &str,
    stdin: Stdio,
    plan: &homestead_core::resources::Plan,
) -> Result<()> {
    let file = verified(runner, pin, b"\x7fELF")?;
    Err(runner_command(runner, &file, stdin, plan).exec().into())
}
fn run() -> Result<()> {
    sandbox_user()?;
    let plan = homestead_core::resources::Plan::enforced()?;
    let args: Vec<_> = env::args().skip(1).collect();
    if let [flag, model, runner_pin, model_pin, layers] = args.as_slice() {
        if flag == "--llama" {
            return llama::run(&plan, model, runner_pin, model_pin, layers.parse()?);
        }
    }
    if let [flag, pin] = args.as_slice() {
        if flag == "--resident" {
            return execute(RESIDENT_RUNNER, pin, Stdio::inherit(), &plan);
        }
    }
    if plan.render.is_some() {
        return fail("accelerator_scope");
    }
    let assessment = match args.as_slice() {
        [] => false,
        [flag] if flag == "--assessment" => true,
        _ => return fail("invalid_role"),
    };
    let request: Request = serde_json::from_slice(&private::stdin(262144)?)?;
    request.adapter.validate()?;
    match request.adapter {
        Adapter::Local {
            model,
            runner_sha256,
        } => {
            // A fresh process per turn. The runner sees one JSON request on
            // stdin and returns one JSON action. No shell or argument templating.
            let (runner, instruction) = if assessment {
                (ADVISOR_RUNNER,"Evaluate only these aggregate security signals. Return one JSON object with exactly one level field, normal, review or alert. No actions.")
            } else {
                (LOCAL_RUNNER, INSTRUCTION)
            };
            let bytes = serde_json::to_vec(
                &json!({"model":model,"instruction":instruction,"context":request.context}),
            )?;
            let fd = unsafe { libc::memfd_create(c"model-context".as_ptr(), libc::MFD_CLOEXEC) };
            if fd < 0 {
                return fail("model_input");
            }
            let mut input = unsafe { std::fs::File::from_raw_fd(fd) };
            input.write_all(&bytes)?;
            input.rewind()?;
            execute(runner, &runner_sha256, Stdio::from(input), &plan)
        }
        Adapter::Api {
            model,
            endpoint,
            ca_sha256,
        } if !assessment => api(&endpoint, &model, ca_sha256.as_deref(), &request.context),
        _ => fail("advisor_local_only"),
    }
}

fn main() {
    if let Err(e) = run() {
        std::process::exit(match e.to_string().as_str() {
            "limits_unenforced" | "limits_missing" => 71,
            "runner_changed" | "runner_format" => 72,
            "accelerator_scope" | "accelerator_changed" => 73,
            "engine_start" | "engine_stopped" => 74,
            "engine_response" => 75,
            "engine_network" => 76,
            "engine_accelerator" => 77,
            _ => 1,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn api_returns_only_one_complete_matching_structured_reply() {
        let mut reply = json!({"model":"local-fixture","choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"{\"tool\":\"inventory\"}"}}]});
        let parse = |r: &Value| api_content(&serde_json::to_vec(r).unwrap(), "local-fixture");
        assert!(parse(&reply).is_ok());
        for (field, value) in [
            ("finish_reason", json!("length")),
            (
                "message",
                json!({"role":"assistant","content":"{\"tool\":\"shell\"}"}),
            ),
        ] {
            let mut bad = reply.clone();
            bad["choices"][0][field] = value;
            assert!(parse(&bad).is_err());
        }
        reply["model"] = json!("other");
        assert!(parse(&reply).is_err());
    }
}
