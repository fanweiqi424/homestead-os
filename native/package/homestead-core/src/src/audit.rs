//! Verify the active journal and all retained segments as a single chain.
//! The atomic index commits the tip and the last retired segment's hash.
//! Defending against a privileged rewrite of both still needs a witness.
use crate::{crypto, fail, private, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const LEGACY_LIMIT: u64 = 8 * 1024 * 1024;
const ROTATE: u64 = 512 * 1024;
const KEEP: usize = 4;
const WINDOW: usize = 128;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Head {
    pub sequence: u64,
    pub hash: String,
}
fn genesis() -> Head {
    Head {
        sequence: 0,
        hash: "0".repeat(64),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Index {
    tip: Head,
    floor: Head,
    segments: Vec<Head>,
}
impl Index {
    fn new(tip: Head) -> Self {
        Self {
            tip,
            floor: genesis(),
            segments: vec![],
        }
    }
    fn load(path: &Path) -> Result<Self> {
        let data = private::read(path, 4096)?;
        let index = match serde_json::from_slice::<Self>(&data) {
            Ok(v) => v,
            Err(_) => Self::new(serde_json::from_slice(&data)?),
        };
        if index.segments.len() > KEEP
            || !private::digest(&index.tip.hash)
            || !private::digest(&index.floor.hash)
            || (index.floor.sequence == 0 && index.floor != genesis())
            || (index.floor.sequence > 0 && index.segments.len() != KEEP)
            || index.segments.iter().any(|h| !private::digest(&h.hash))
        {
            return fail("audit_index");
        }
        Ok(index)
    }
    fn start(&self) -> &Head {
        self.segments.last().unwrap_or(&self.floor)
    }
    fn segment(dir: &Path, head: &Head) -> PathBuf {
        dir.join(format!("sealed-{}", head.hash))
    }
    fn verify(&self, dir: &Path, active: &Path, count: &str) -> Result<u16> {
        let mut head = self.floor.clone();
        let mut recent = 0;
        for end in &self.segments {
            if end.sequence <= head.sequence {
                return fail("audit_index");
            }
            let bytes = private::read(&Self::segment(dir, end), LEGACY_LIMIT)?;
            self.extend(&bytes, &mut head, count, &mut recent)?;
            if head != *end {
                return fail("audit_segment");
            }
        }
        self.extend(
            &private::read(active, LEGACY_LIMIT)?,
            &mut head,
            count,
            &mut recent,
        )?;
        if head != self.tip {
            return fail("audit_head");
        }
        Ok(recent)
    }
    fn extend(&self, bytes: &[u8], head: &mut Head, count: &str, recent: &mut u16) -> Result<()> {
        for line in bytes.split_inclusive(|v| *v == b'\n') {
            if !line.ends_with(b"\n") || line.len() > 1024 {
                return fail("audit_incomplete");
            }
            let r: Record = serde_json::from_slice(line)?;
            if r.schema != 1
                || Some(r.sequence) != head.sequence.checked_add(1)
                || r.sequence > self.tip.sequence
                || r.previous != head.hash
                || !private::digest(&r.evidence)
                || !private::digest(&r.subject)
                || !valid_label(&r.event)
            {
                return fail("audit_chain");
            }
            head.sequence = r.sequence;
            head.hash = crypto::hash(line)?;
            if r.event == count && self.tip.sequence - r.sequence < WINDOW as u64 {
                *recent += 1;
            }
        }
        Ok(())
    }
    fn retire(&self, dir: &Path) -> Result<()> {
        // This exact segment was verified before publication. Never glob
        // or follow links, even on recovery after publication but before GC.
        let old = Self::segment(dir, &self.floor);
        if self.floor.sequence > 0 && (old.try_exists()? || old.is_symlink()) {
            let data = private::read(&old, LEGACY_LIMIT)?;
            let last = data
                .split_inclusive(|v| *v == b'\n')
                .last()
                .ok_or("audit_segment")?;
            if crypto::hash(last)? != self.floor.hash {
                return fail("audit_segment");
            }
            fs::remove_file(old)?;
            File::open(dir)?.sync_all()?;
        }
        Ok(())
    }
}

fn valid_label(event: &str) -> bool {
    !event.is_empty()
        && event.len() <= 64
        && event.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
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
    writing: bool,
    dir: PathBuf,
    index: Index,
    pub head: Head,
}
fn append_file(path: &Path) -> Result<File> {
    Ok(OpenOptions::new()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?)
}

impl Journal {
    /// Count only labels in the last verified window, including across rotation.
    pub fn recent(&self, name: &str) -> Result<u16> {
        if Index::load(&self.dir.join("head"))? != self.index {
            return fail("audit_head");
        }
        self.index.verify(&self.dir, &self.dir.join("events"), name)
    }
    pub fn open(dir: &Path) -> Result<Self> {
        private::mkdir(dir)?;
        let guard = private::lock(&dir.join("lock"))?;
        let path = dir.join("head");
        let file = dir.join("events");
        let exists = |p: &Path| -> Result<bool> { Ok(p.try_exists()? || p.is_symlink()) };
        if !exists(&path)? {
            // Only an unused journal may be initialized. A lost index
            // must never reset a chain, including an empty active suffix.
            if fs::read_dir(dir)?.any(|e| e.map_or(true, |e| e.file_name() != "lock")) {
                return fail("audit_head");
            }
            private::atomic(&path, &serde_json::to_vec(&Index::new(genesis()))?)?;
        }
        let index = Index::load(&path)?;
        if !exists(&file)? {
            if index.start() == &index.tip {
                // First open, or a crash after publishing a sealed segment.
                private::atomic(&file, b"")?;
            } else {
                // A crash between rename and index publication. The old
                // head must still verify all bytes before rolling back.
                let candidate = Index::segment(dir, &index.tip);
                index.verify(dir, &candidate, "")?;
                fs::rename(candidate, &file)?;
                File::open(dir)?.sync_all()?;
            }
        }
        index.verify(dir, &file, "")?;
        index.retire(dir)?;
        Ok(Self {
            _lock: guard,
            log: append_file(&file)?,
            writing: false,
            dir: dir.to_owned(),
            head: index.tip.clone(),
            index,
        })
    }

    pub fn rotate(&mut self) -> Result<()> {
        if self.writing {
            return fail("audit_reopen");
        }
        // Do not let repeated short rolls evict the assessment window.
        if self
            .head
            .sequence
            .saturating_sub(self.index.start().sequence)
            < WINDOW as u64
        {
            return fail("audit_short");
        }
        self.recent("")?;
        let active = self.dir.join("events");
        let sealed = Index::segment(&self.dir, &self.head);
        if sealed.try_exists()? || sealed.is_symlink() {
            return fail("audit_collision");
        }
        self.log.sync_all()?;
        self.writing = true;
        fs::rename(&active, &sealed)?;
        File::open(&self.dir)?.sync_all()?;
        let mut next = self.index.clone();
        next.segments.push(self.head.clone());
        if next.segments.len() > KEEP {
            next.floor = next.segments.remove(0);
        }
        private::atomic(&self.dir.join("head"), &serde_json::to_vec(&next)?)?;
        private::atomic(&active, b"")?;
        self.log = append_file(&active)?;
        self.index = next;
        self.index.retire(&self.dir)?;
        self.writing = false;
        Ok(())
    }
    pub fn event(&mut self, event: &'static str, subject: &str, evidence: &[u8]) -> Result<()> {
        if self.writing {
            return fail("audit_reopen");
        }
        if !valid_label(event) {
            return fail("audit_event");
        }
        let record = Record {
            schema: 1,
            sequence: self.head.sequence.checked_add(1).ok_or("audit_full")?,
            previous: self.head.hash.clone(),
            time_ms: SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis() as u64,
            event: event.to_owned(),
            subject: crypto::hash(subject.as_bytes())?,
            evidence: crypto::hash(evidence)?,
        };
        let mut line = serde_json::to_vec(&record)?;
        line.push(b'\n');
        if self.log.metadata()?.len() + line.len() as u64 > ROTATE {
            self.rotate()?;
        }
        let head = Head {
            sequence: record.sequence,
            hash: crypto::hash(&line)?,
        };
        self.writing = true;
        self.log.write_all(&line)?;
        self.log.sync_all()?;
        let mut next = self.index.clone();
        next.tip = head.clone();
        private::atomic(&self.dir.join("head"), &serde_json::to_vec(&next)?)?;
        self.head = head;
        self.index = next;
        self.writing = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interrupted_rotation_retains_continuity_and_detects_modified_archives() {
        let dir = std::env::temp_dir().join(private::random().unwrap());
        let mut j = Journal::open(&dir).unwrap();
        for _ in 0..WINDOW {
            j.event("revoked", "a", b"x").unwrap();
        }
        let end = j.head.clone();
        let archive = Index::segment(&dir, &end);
        drop(j);
        fs::rename(dir.join("events"), &archive).unwrap();
        let mut j = Journal::open(&dir).unwrap();
        assert_eq!(j.head, end);
        j.rotate().unwrap();
        assert!(j.rotate().is_err());
        drop(j);
        // Simulate the second crash point after the index was committed.
        fs::remove_file(dir.join("events")).unwrap();
        let mut j = Journal::open(&dir).unwrap();
        j.event("granted", "b", b"y").unwrap();
        assert_eq!(j.recent("revoked").unwrap(), 127);
        assert_eq!(j.recent("granted").unwrap(), 1);
        drop(j);
        let bytes = fs::read(&archive).unwrap();
        fs::write(&archive, &bytes[..bytes.len() - 1]).unwrap();
        assert!(Journal::open(&dir).is_err());
        fs::remove_file(&archive).unwrap();
        assert!(Journal::open(&dir).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn rollover_keeps_bounded_history_and_migrates_legacy_heads() {
        let dir = std::env::temp_dir().join(private::random().unwrap());
        let mut j = Journal::open(&dir).unwrap();
        j.event("test", "a", b"x").unwrap();
        let old = serde_json::to_vec(&j.head).unwrap();
        drop(j);
        private::atomic(&dir.join("head"), &old).unwrap();
        let mut j = Journal::open(&dir).unwrap();
        for _ in 0..KEEP + 2 {
            for _ in 0..WINDOW {
                j.event("revoked", "a", b"x").unwrap();
            }
            j.rotate().unwrap();
        }
        assert_eq!(j.index.floor.sequence, 1 + WINDOW as u64 * 2);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), KEEP + 3);
        let n = j.head.sequence;
        drop(j);
        assert_eq!(Journal::open(&dir).unwrap().head.sequence, n);
        fs::remove_dir_all(dir).unwrap();
    }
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
