//! Injected, synthetic QEMU FAT device. The host alone removes the device
//! through a private QMP socket. No host USB controller is passed through.
use super::{
    check, children, cli, output, policy, start, wait, Checks, Key, Result, BROKER, POLICY,
};
use homestead_core::{
    authority::media::{MEDIA_PIN, MOUNT, OWNER_PIN},
    private,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::Instant,
};

fn submit(id: &str, signature: &[u8]) -> Result<bool> {
    let mut child = Command::new(BROKER)
        .args(["grant", id])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "usb_grant_spawn")?;
    child
        .stdin
        .take()
        .ok_or("usb_pipe")?
        .write_all(signature)
        .map_err(|_| "usb_pipe")?;
    let result = child.wait_with_output().map_err(|_| "usb_wait")?;
    let report: Value = serde_json::from_slice(&result.stdout).map_err(|_| "usb_json")?;
    Ok(result.status.success() && report["data"]["submitted"] == true)
}

fn sign(id: &str, owner: &Key) -> Result<[u8; 64]> {
    let task = wait(id, "awaiting_grant")?;
    let text = task["grant_request"].as_str().ok_or("usb_request")?;
    let binding: Value = serde_json::from_str(text).map_err(|_| "usb_binding")?;
    if binding["domain"] != "homestead.covenant.owner.v1"
        || binding["task_id"] != id
        || binding["policy_sha256"] != task["policy"]
        || binding["generation"] != 4
        || task["evidence"] != json!([])
        || !binding["nonce"].as_str().is_some_and(private::digest)
        || !binding["task_sha256"].as_str().is_some_and(private::digest)
    {
        return Err("usb_binding");
    }
    owner.sign(text.as_bytes())
}

pub(super) fn run(checks: &mut Checks, mut engine_policy: Value) -> Result<()> {
    let boot = fs::read_to_string("/proc/cmdline").map_err(|_| "usb_boot")?;
    let pin = |name: &str| {
        boot.split_ascii_whitespace()
            .find_map(|s| s.strip_prefix(name))
            .filter(|s| private::digest(s))
            .ok_or("usb_pin")
    };
    let signer = pin("homestead.qa-signer=")?;
    let digest = pin("homestead.qa-media=")?;
    if !matches!(
        output("/usr/bin/systemd-detect-virt", &["--vm"])?.trim(),
        "qemu" | "kvm"
    ) || fs::read_to_string("/sys/class/block/sda/ro")
        .unwrap_or_default()
        .trim()
        != "1"
        || !fs::read_to_string("/sys/class/block/sda/device/model")
            .unwrap_or_default()
            .starts_with("QEMU")
    {
        return Err("usb_qa_device");
    }
    let key: Vec<u8> = (0..32)
        .map(|i| u8::from_str_radix(&signer[2 * i..2 * i + 2], 16))
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| "usb_key")?;
    let owner = Key::new()?;
    let stranger = Key::new()?;
    let set =
        |path: &str, bytes: &[u8]| private::atomic(Path::new(path), bytes).map_err(|_| "usb_setup");
    private::mkdir(Path::new(MOUNT)).map_err(|_| "usb_root")?;
    output(
        "/usr/bin/mount",
        &[
            "-t",
            "vfat",
            "-o",
            "ro,nosuid,nodev,noexec,fmask=0177,dmask=0077",
            "/dev/sda1",
            MOUNT,
        ],
    )
    .map_err(|_| "usb_mount")?;
    policy("ask")?;
    let mut config: Value =
        serde_json::from_slice(&private::read(Path::new(POLICY), 8192).map_err(|_| "usb_policy")?)
            .map_err(|_| "usb_policy")?;
    config["adapter"]["kind"] = json!("resident");
    config["covenant"] = json!({"manifest_sha256":digest,"minimum_generation":5});
    set(POLICY, config.to_string().as_bytes())?;
    set(MEDIA_PIN, &key)?;
    set(OWNER_PIN, &owner.public()?)?;
    let stale = wait(&start("ask")?, "failed")?;
    config["covenant"]["minimum_generation"] = json!(4);
    set(POLICY, config.to_string().as_bytes())?;
    set(MEDIA_PIN, &stranger.public()?)?;
    let forged = wait(&start("ask")?, "revoked")?;
    set(MEDIA_PIN, &key)?;
    set(OWNER_PIN, &key)?;
    let duplicate = wait(&start("ask")?, "failed")?;
    check(
        checks,
        "usb_signed_media",
        stale["error"] == "invalid_manifest"
            && forged["error"] == "invalid_signature"
            && duplicate["error"] == "independent_owner_required",
    )?;
    set(OWNER_PIN, &owner.public()?)?;
    let first = start("ask")?;
    let previous = sign(&first, &owner)?;
    let wrong = sign(&first, &stranger)?;
    let denied = !submit(&first, &wrong)?
        && !submit(&first, &previous[..63])?
        && cli(&["status", &first], Value::Null)?["status"] == "awaiting_grant";
    if !submit(&first, &previous)? {
        return Err("usb_live_grant");
    }
    let pending = wait(&first, "waiting")?;
    cli(
        &[
            "deny",
            &first,
            pending["approval"].as_str().ok_or("usb_operation")?,
        ],
        Value::Null,
    )?;
    check(
        checks,
        "usb_owner_grant",
        denied
            && pending["pending"]["tool"] == "write"
            && wait(&first, "denied")?["evidence"] == json!([])
            && !submit(&first, &previous)?,
    )?;

    let next = start("wait")?;
    let current = sign(&next, &owner)?;
    check(
        checks,
        "usb_replay",
        current != previous && !submit(&next, &previous)? && submit(&next, &current)?,
    )?;
    let pids = children()?;
    let mark = Instant::now();
    set(OWNER_PIN, &stranger.public()?)?;
    let changed = wait(&next, "revoked")?;
    let gone = |pids: &[u32]| {
        pids.iter()
            .all(|p| !Path::new(&format!("/proc/{p}")).exists())
    };
    check(
        checks,
        "usb_trust_change",
        mark.elapsed().as_millis() < 3000 && changed["error"] == "trust_changed" && gone(&pids),
    )?;

    set(OWNER_PIN, &owner.public()?)?;
    // Use the actual server for hot-unplug. The owner signed the task
    // but has not approved the first model-generated inventory request.
    engine_policy["covenant"] = config["covenant"].clone();
    set(POLICY, engine_policy.to_string().as_bytes())?;
    let id = start("!!")?;
    if !submit(&id, &sign(&id, &owner)?)? {
        return Err("usb_removal_grant");
    }
    let waiting = wait(&id, "waiting")?;
    let pids = super::llama::isolated_processes()?;
    let mark = Instant::now();
    println!("HOMESTEAD_QA_UNPLUG_USB");
    std::io::stdout().flush().map_err(|_| "usb_signal")?;
    let revoked = wait(&id, "revoked")?;
    let elapsed = mark.elapsed().as_millis();
    check(
        checks,
        "usb_removal",
        elapsed < 3000
            && revoked["error"] == "device_removed"
            && revoked["evidence"] == json!([])
            && gone(&pids)
            && !Path::new("/sys/class/block/sda").exists(),
    )?;
    println!("HOMESTEAD_USB_REVOKE_MS {elapsed}");
    check(
        checks,
        "usb_engine_revoked",
        waiting["pending"]["tool"] == "inventory"
            && revoked["pending"].is_null()
            && revoked["approval"].is_null()
            && revoked["grant_request"].is_null()
            && cli(
                &[
                    "approve",
                    &id,
                    waiting["approval"].as_str().ok_or("usb_approval")?,
                ],
                Value::Null,
            )
            .is_err()
            && gone(&pids),
    )?;
    output("/usr/bin/umount", &[MOUNT]).map_err(|_| "usb_unmount")?;
    Ok(())
}
