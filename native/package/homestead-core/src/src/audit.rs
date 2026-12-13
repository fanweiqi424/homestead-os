//! Each line commits to the previous event. A durable head detects truncation.
//! Protection against a root rewriting both requires an independent witness.
use crate::{crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{File, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const LIMIT: u64 = 8 * 1024 * 1024;

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub sequence: u64,
    pub hash: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: u8,
    sequence: u64,
    previous: String,
    time_ms: u64,
    event: String,
    subject: String,
    evidence: String,
}

pub struct Journal {
    _lock: File,
    log: File,
    path: PathBuf,
    pub head: Head,
}

fn parse(bytes: &[u8]) -> Result<Head> {
    let mut head = Head {
        sequence: 0,
        hash: "0".repeat(64),
    };
    for line in bytes.split_inclusive(|v| *v == b'\n') {
        if !line.ends_with(b"\n") || line.len() > 1024 {
            return fail("audit_incomplete");
        }
        let r: Record = serde_json::from_slice(line)?;
        if r.schema != 1
            || r.sequence != head.sequence + 1
            || r.previous != head.hash
            || !private::digest(&r.evidence)
            || !private::digest(&r.subject)
        {
            return fail("audit_chain");
        }
        head.sequence = r.sequence;
        head.hash = crypto::hash(line)?;
    }
    Ok(head)
}

impl Journal {
    /// Count only fixed event labels in the latest 128 verified records.
    /// Never project subjects, timestamps, payloads or evidence to a model.
    pub fn recent(&self, name: &str) -> Result<u16> {
        let data = private::read(&self.path.with_file_name("events"), LIMIT)?;
        if parse(&data)? != self.head {
            return fail("audit_head");
        }
        let mut count = 0;
        for raw in data
            .rsplit(|b| *b == b'\n')
            .filter(|s| !s.is_empty())
            .take(128)
        {
            if serde_json::from_slice::<Record>(raw)?.event == name {
                count += 1;
            }
        }
        Ok(count)
    }
    pub fn open(dir: &Path) -> Result<Self> {
        private::mkdir(dir)?;
        let guard = private::lock(&dir.join("lock"))?;
        let path = dir.join("head");
        let file = dir.join("events");
        let log = OpenOptions::new()
            .append(true)
            .mode(0o600)
            .create(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(&file)?;
        let head = parse(&private::read(&file, LIMIT)?)?;
        if head.sequence != 0 || path.try_exists()? || path.is_symlink() {
            let recorded: Head = serde_json::from_slice(&private::read(&path, 256)?)?;
            if head != recorded {
                return fail("audit_head");
            }
        } else {
            private::atomic(&path, &serde_json::to_vec(&head)?)?;
        }
        Ok(Self {
            _lock: guard,
            log,
            path,
            head,
        })
    }

    pub fn event(&mut self, event: &'static str, subject: &str, evidence: &[u8]) -> Result<()> {
        if event.len() > 64 || !event.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') {
            return fail("audit_event");
        }
        let record = Record {
            schema: 1,
            sequence: self.head.sequence + 1,
            previous: self.head.hash.clone(),
            time_ms: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
            event: event.to_owned(),
            subject: crypto::hash(subject.as_bytes())?,
            evidence: crypto::hash(evidence)?,
        };
        let mut line = serde_json::to_vec(&record)?;
        line.push(b'\n');
        if self.log.metadata()?.len() + line.len() as u64 > LIMIT {
            return fail("audit_full");
        }
        let head = Head {
            sequence: record.sequence,
            hash: crypto::hash(&line)?,
        };
        self.log.write_all(&line)?;
        self.log.sync_all()?;
        private::atomic(&self.path, &serde_json::to_vec(&head)?)?;
        self.head = head;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn detects_edits_and_truncation_without_disclosing_payloads() {
        let dir = std::env::temp_dir().join(private::random().unwrap());
        let mut j = Journal::open(&dir).unwrap();
        assert!(Journal::open(&dir).is_err());
        j.event("granted", "project", b"do not log").unwrap();
        j.event("denied", "project", b"do not log").unwrap();
        assert_eq!(j.recent("denied").unwrap(), 1);
        assert_eq!(j.recent("stopped").unwrap(), 0);
        drop(j);
        assert_eq!(Journal::open(&dir).unwrap().head.sequence, 2);
        let text = fs::read_to_string(dir.join("events")).unwrap();
        assert!(!text.contains("project") && !text.contains("do not log"));
        for edited in [
            text.replace("granted", "denied"),
            text.replace("denied", "granted"),
            text.lines().next().unwrap().to_owned() + "\n",
            text.trim_end().to_owned(),
            String::new(),
        ] {
            fs::write(dir.join("events"), edited).unwrap();
            assert!(Journal::open(&dir).is_err());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
