"""Host-only output handling. This module never reads commands, history or user configuration."""
import base64
import hashlib
import re

ROW = re.compile(rb"(test_[A-Za-z0-9_]+) \(([A-Za-z0-9_.]+)\.\1\) \.\.\. ok\n")
END = re.compile(rb"\n-{70}\nRan ([1-9][0-9]*) tests? in ([0-9]+\.[0-9]+)s\n\nOK\n")
VOCAB_SHA256 = "446a9538cb6c348e3516120d7c08b09f57c36495e2acfffe59a5bf8b0cfb1a2d"


def render(label, status, output, full=False):
    """Summarize just one complete verbose unittest success with no other content."""
    if status != 0 or full:
        return output
    cursor, ids = 0, set()
    while row := ROW.match(output, cursor):
        if row.groups() in ids:
            return output
        ids.add(row.groups())
        cursor = row.end()
    footer = END.fullmatch(output, cursor)
    if not footer or footer[1] != str(len(ids)).encode():
        return output
    return label.encode("ascii") + b" " + footer[1] + b" passed in " + footer[2] + b"s\n"


def load_vocab(path):
    """The optional measurement input is a published rank table, never executable code."""
    if path.is_symlink() or not path.is_file() or path.stat().st_size > 4_000_000:
        raise ValueError("Expected a bounded regular vocabulary file")
    data = path.read_bytes()
    if hashlib.sha256(data).hexdigest() != VOCAB_SHA256:
        raise ValueError("Expected the pinned o200k_base vocabulary")
    return {base64.b64decode(key, validate=True): int(rank)
            for key, rank in (line.split() for line in data.splitlines())}


# Specialization of the published o200k_base pre-token boundaries for ordinary
# ASCII test output. No Unicode approximations or network tokenizer calls.
WORD = rb"(?i:'s|'t|'re|'ve|'m|'ll|'d)?"
PREFIX = rb"[^\r\nA-Za-z0-9]?"
PART = re.compile(b"|".join([
    PREFIX + rb"[A-Z]*[a-z]+" + WORD, PREFIX + rb"[A-Z]+[a-z]*" + WORD,
    rb"[0-9]{1,3}", rb" ?[^\sA-Za-z0-9]+[\r\n/]*", rb"\s*[\r\n]+", rb"\s+(?!\S)", rb"\s+",
]))


def tokens(data, vocab):
    if not data.isascii() or b"<|" in data:
        raise ValueError("Measure only ordinary ASCII test output")
    total = 0
    for word in PART.findall(data):
        if word in vocab:
            total += 1
            continue
        pieces = [bytes([b]) for b in word]
        while len(pieces) > 1:
            rank, pos = min((vocab.get(pieces[i] + pieces[i + 1], 2**32), i)
                            for i in range(len(pieces) - 1))
            if rank == 2**32:
                break
            pieces[pos:pos+2] = [pieces[pos] + pieces[pos+1]]
        total += len(pieces)
    return total
