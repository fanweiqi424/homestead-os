//! One connected simulated Covenant transport. A reconnect always needs a
//! new session and fresh proof. No device enumeration, ID or mount lookup.
use crate::{crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt},
        io::AsRawFd,
        net::UnixStream,
    },
    path::{Path, PathBuf},
    time::Duration,
};

const DOMAIN: &str = "homestead.covenant.grant.v1";
const PROOF_MS: u64 = 1000;

pub(super) fn clock_ms() -> Result<u64> {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut ts) } != 0 {
        return fail("clock_unavailable");
    }
    Ok(ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000)
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Challenge {
    pub domain: String,
    pub nonce: String,
    pub session: String,
    pub policy: String,
    pub task: String,
    pub operation: String,
    pub sequence: u64,
    pub deadline_ms: u64,
}

pub struct Device {
    channel: UnixStream,
    endpoint: Option<(PathBuf, u64, u64)>,
    key: [u8; 32],
    session: String,
    policy: String,
    task: String,
    deadline: u64,
    sequence: u64,
    revoked: bool,
}

impl Device {
    pub fn connect(
        pin: &Path,
        socket: &Path,
        policy: &str,
        task: &str,
        seconds: u32,
    ) -> Result<Self> {
        private::directory(pin.parent().ok_or("invalid_path")?, 0, false)?;
        private::directory(socket.parent().ok_or("invalid_path")?, 0, true)?;
        let meta = std::fs::symlink_metadata(socket)?;
        if !meta.file_type().is_socket() || meta.uid() != 0 {
            return fail("untrusted_device_peer");
        }
        let key = private::limited(private::regular(pin, 0, false)?, 32)?
            .try_into()
            .map_err(|_| "invalid_device_key")?;
        let channel = UnixStream::connect(socket)?;
        let mut cred = libc::ucred {
            pid: 0,
            uid: u32::MAX,
            gid: u32::MAX,
        };
        let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
        if unsafe {
            libc::getsockopt(
                channel.as_raw_fd(),
                libc::SOL_SOCKET,
                libc::SO_PEERCRED,
                (&mut cred as *mut libc::ucred).cast(),
                &mut len,
            )
        } != 0
            || len as usize != std::mem::size_of::<libc::ucred>()
            || cred.uid != 0
            || cred.pid <= 1
        {
            return fail("untrusted_device_peer");
        }
        let mut device = Self::start(channel, key, policy, task, seconds)?;
        device.endpoint = Some((socket.to_path_buf(), meta.dev(), meta.ino()));
        device.check()?;
        Ok(device)
    }

    fn start(
        channel: UnixStream,
        key: [u8; 32],
        policy: &str,
        task: &str,
        seconds: u32,
    ) -> Result<Self> {
        if !private::digest(policy) || !private::digest(task) || !(5..=3600).contains(&seconds) {
            return fail("invalid_binding");
        }
        channel.set_write_timeout(Some(Duration::from_millis(PROOF_MS)))?;
        let mut dev = Self {
            channel,
            endpoint: None,
            key,
            session: private::random()?,
            policy: policy.to_owned(),
            task: task.to_owned(),
            deadline: clock_ms()? + seconds as u64 * 1000,
            sequence: 0,
            revoked: false,
        };
        dev.prove(&crypto::hash(b"start")?)?;
        Ok(dev)
    }

    pub fn session(&self) -> &str {
        &self.session
    }

    fn ready(&self) -> Result<()> {
        if self.revoked || clock_ms()? >= self.deadline {
            return fail("grant_expired");
        }
        if let Some((path, dev, ino)) = &self.endpoint {
            if !std::fs::symlink_metadata(path).is_ok_and(|m| {
                m.file_type().is_socket() && m.uid() == 0 && m.dev() == *dev && m.ino() == *ino
            }) {
                return fail("device_removed");
            }
        }
        // The peer may only send exactly one signature in response to a
        // challenge. EOF, data between frames and all poll errors revoke.
        let mut fd = libc::pollfd {
            fd: self.channel.as_raw_fd(),
            events: libc::POLLIN | libc::POLLRDHUP,
            revents: 0,
        };
        if unsafe { libc::poll(&mut fd, 1, 0) } != 0 {
            return fail("device_removed");
        }
        Ok(())
    }
    pub fn check(&mut self) -> Result<()> {
        if let Err(e) = self.ready() {
            self.revoked = true;
            return Err(e);
        }
        Ok(())
    }

    pub fn prove(&mut self, operation: &str) -> Result<()> {
        self.check()?;
        self.revoked = true;
        if !private::digest(operation) {
            return fail("invalid_operation");
        }
        self.sequence += 1;
        let message = Challenge {
            domain: DOMAIN.to_owned(),
            nonce: private::random()?,
            session: self.session.clone(),
            policy: self.policy.clone(),
            task: self.task.clone(),
            operation: operation.to_owned(),
            sequence: self.sequence,
            deadline_ms: self.deadline,
        };
        let bytes = serde_json::to_vec(&message)?;
        let timeout = (clock_ms()? + PROOF_MS).min(self.deadline);
        self.channel
            .write_all(&bytes)
            .and_then(|_| self.channel.write_all(b"\n"))
            .map_err(|_| "device_removed")?;
        let mut sig = [0u8; 64];
        let mut n = 0;
        while n < sig.len() {
            let ms = timeout.saturating_sub(clock_ms()?);
            if ms == 0 {
                return fail("proof_timeout");
            }
            self.channel
                .set_read_timeout(Some(Duration::from_millis(ms)))?;
            let count = self
                .channel
                .read(&mut sig[n..])
                .map_err(|_| "proof_timeout")?;
            if count == 0 {
                return fail("device_removed");
            }
            n += count;
        }
        if clock_ms()? >= timeout {
            return fail("proof_timeout");
        }
        crypto::verify(&self.key, &sig, &bytes)?;
        self.revoked = false;
        self.check()
    }
}

#[cfg(test)]
#[path = "../simulation.rs"]
mod simulation;

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::BufRead, sync::mpsc, thread};

    #[test]
    fn fresh_challenge_and_removal_revoke_session() {
        let key = simulation::Key::new().unwrap();
        let pk = key.public().unwrap();
        let (client, server) = UnixStream::pair().unwrap();
        let (tx, rx) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut io = std::io::BufReader::new(server);
            let mut nonces = vec![];
            for i in 1..=2 {
                let mut data = vec![];
                io.read_until(b'\n', &mut data).unwrap();
                data.pop();
                let c: Challenge = serde_json::from_slice(&data).unwrap();
                assert_eq!(c.domain, DOMAIN);
                assert_eq!(c.policy, "1".repeat(64));
                assert_eq!(c.task, "2".repeat(64));
                assert_eq!(c.sequence, i);
                assert!(!nonces.contains(&c.nonce));
                nonces.push(c.nonce);
                if i == 2 {
                    assert_eq!(c.operation, "3".repeat(64));
                }
                io.get_mut().write_all(&key.sign(&data).unwrap()).unwrap();
            }
            rx.recv().unwrap();
        });
        let mut d = Device::start(client, pk, &"1".repeat(64), &"2".repeat(64), 60).unwrap();
        d.prove(&"3".repeat(64)).unwrap();
        tx.send(()).unwrap();
        worker.join().unwrap();
        assert!(d.check().is_err());
        assert!(d.prove(&"4".repeat(64)).is_err());
    }

    #[test]
    fn replay_and_wrong_key_are_rejected() {
        for incorrect_key in [false, true] {
            let key = simulation::Key::new().unwrap();
            let pk = if incorrect_key {
                simulation::Key::new().unwrap().public().unwrap()
            } else {
                key.public().unwrap()
            };
            let (client, server) = UnixStream::pair().unwrap();
            let worker = thread::spawn(move || {
                let mut r = std::io::BufReader::new(server);
                let mut buf = Vec::new();
                r.read_until(b'\n', &mut buf).unwrap();
                buf.pop();
                let sig = key.sign(&buf).unwrap();
                r.get_mut().write_all(&sig).unwrap();
                if !incorrect_key {
                    buf.clear();
                    r.read_until(b'\n', &mut buf).unwrap();
                    r.get_mut().write_all(&sig).unwrap();
                }
            });
            let result = Device::start(client, pk, &"a".repeat(64), &"b".repeat(64), 60);
            if incorrect_key {
                assert!(result.is_err());
            } else {
                let mut d = result.unwrap();
                assert_eq!(
                    d.prove(&"e".repeat(64)).unwrap_err().to_string(),
                    "invalid_signature"
                );
                assert!(d.check().is_err());
            }
            worker.join().unwrap();
        }
    }
    #[test]
    fn mere_presence_or_truncated_proof_never_grants() {
        for n in [0, 1, 63, 64] {
            let (a, mut b) = UnixStream::pair().unwrap();
            b.write_all(&vec![0; n]).unwrap();
            drop(b);
            assert!(Device::start(a, [0; 32], &"a".repeat(64), &"b".repeat(64), 60).is_err());
        }
    }
}
