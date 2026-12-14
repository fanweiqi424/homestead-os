"""Generate a tiny deterministic Llama test vector, never a shipped model.

One causal attention head compares counts of two input bytes. The first
context has one opening brace and two exclamation marks. New nested tool
observations change the sign of the comparison. The output projection
spells a short action in several tokens. No training or fetched weights.
"""
from struct import pack


def string(s):
    data = s.encode()
    return pack("<Q", len(data)) + data


def fixture():
    width = 32
    words = ['{"tool":"', 'inventory', 'finish', '","answer":"', 'cpu', '"}']
    vocab = ["<unk>", "<s>", "</s>"] + [f"<0x{i:02X}>" for i in range(256)] + words
    kinds = [2, 3, 3] + [6] * 256 + [1] * len(words)
    fields = []

    def field(key, kind, data):
        fields.append(string(key) + pack("<I", kind) + data)

    field("general.architecture", 8, string("llama"))
    field("general.name", 8, string("homestead-synthetic-qa"))
    for name, count in (("context_length", 4096), ("embedding_length", width),
                        ("block_count", 1), ("feed_forward_length", width),
                        ("attention.head_count", 1), ("attention.head_count_kv", 1)):
        field("llama." + name, 4, pack("<I", count))
    field("llama.attention.layer_norm_rms_epsilon", 6, pack("<f", 1e-5))
    field("tokenizer.ggml.model", 8, string("llama"))
    field("tokenizer.ggml.tokens", 9, pack("<IQ", 8, len(vocab)) + b"".join(map(string, vocab)))
    field("tokenizer.ggml.token_type", 9, pack("<IQ", 5, len(kinds)) + pack(f"<{len(kinds)}i", *kinds))
    field("tokenizer.ggml.scores", 9, pack("<IQ", 6, len(vocab)) + bytes(len(vocab) * 4))
    tensors, data = [], bytearray()

    def tensor(name, shape, values):
        tensors.append(string(name + ".weight") + pack("<I", len(shape)) +
                       pack(f"<{len(shape)}Q", *shape) + pack("<IQ", 0, len(data)))
        data.extend(pack(f"<{len(values)}f", *values))

    embedding = [0.] * (len(vocab) * width)
    projection = embedding.copy()
    for token in range(259):
        embedding[token * width] = 1.
    for i in range(len(words)):
        embedding[(259 + i) * width + i + 1] = 1.
    # Zero Q and K give uniform causal attention. Place the signed
    # byte count in a separate channel, independent of the last token.
    embedding[(3 + ord("{")) * width + 7] = 1.
    embedding[(3 + ord("!")) * width + 7] = -1.
    for src, dst in ((0, 259), (1, 260), (1, 261), (2, 264), (3, 262),
                     (4, 263), (5, 264), (6, 2)):
        projection[dst * width + src] = 16.
    projection[260 * width + 8] = -4.
    projection[261 * width + 8] = 4.
    tensor("token_embd", (width, len(vocab)), embedding)
    tensor("output", (width, len(vocab)), projection)
    for name in ("output_norm", "blk.0.attn_norm", "blk.0.ffn_norm"):
        tensor(name, (width,), [1.] * width)
    for name in ("attn_q", "attn_k", "attn_v", "attn_output", "ffn_gate", "ffn_up", "ffn_down"):
        matrix = [0.] * (width * width)
        if name == "attn_v":
            matrix[7] = 1.
        if name == "attn_output":
            matrix[8 * width] = 16.
        tensor("blk.0." + name, (width, width), matrix)
    header = pack("<4sIQQ", b"GGUF", 3, len(tensors), len(fields)) + b"".join(fields + tensors)
    return header + bytes(-len(header) % 32) + data
