# Measurements

## Forge equal work, 2026-12-22 NZDT

Four HVF vCPUs, 4096 MiB, no NIC. Each [guest](../../native/package/homestead-core/src/src/bin/homestead-check/forge.rs)
warms each request shape once. Time eleven independent broker processes
and one process requesting eleven copies of C(512,256). Require every
ordered result to equal the independent 153-digit answer. No memoization.
The ratio is computed within each boot. The worker interval includes
launch and decimal conversion. Subtract it from the same broker interval.

| Input | Single request median (range), ms | Eleven singles, ms | Grouped, ms | Grouped child, ms | Results/s grouped | Paired ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `0ac81edc`, historical, one boot | 203.911 (181.269–243.888) | — | — | — | — | — |
| `90f92f14`, three boots | 198.875 (177.190–229.143) | 2202.707 | 202.606 | 12.116 | 54.29 | 10.81× |
| `dc8011a9`, three boots | 198.124 (177.400–222.833) | 2147.505 | 197.528 | 2.032 | 55.69 | 10.87× |

The grouped control took 200.401–204.413 ms. Its eleven child launches
cost 11.856–13.521 ms. The remaining 188.284–192.557 ms included
authorization, journal, integrity, sandbox and teardown. The separate
qualification benchmark repeats the upstream function 256 times per
process and does less formatting. Keep its rates separate. Use
`python3 scripts/summarize.py .artifacts/vm-ID` for [reports](../STATUS.md).

One ordered child instead of eleven reduced the interval to 1.897–2.036 ms.
End-to-end time was 188.226–207.279 ms, 17.957 ms median per result.
Paired ratios were 10.57–11.25×. The separate pidfd wake-up experiment
showed no clear gain. Overhead ranged from 186.194 to 205.382 ms.
Keep the existing bounded wait in the final implementation.

## Integrated Core, 2026-12-14 NZDT

Input `7130d3a8`, four x86-64 HVF vCPUs, 4096 MiB and no NIC. All
[report IDs](../STATUS.md) refer to the same clean kernel and root.

The [benchmark](../../scripts/guest_benchmark.rs) ran on three separate
disposable boots. Each reached multi-user with seven running services,
zero failed services and no resident Core manager. Each inventory mode
had a warm-up and 11 timed calls per boot. All 99 timed calls passed.

| Measurement | Median | Minimum to maximum |
| --- | ---: | ---: |
| Kernel boot to multi-user entry | 2.235 s | 2.229–2.316 s |
| Idle RAM, total less available | 191.39 MiB | 189.67–195.06 MiB |
| Idle CPU over five seconds | 0.00% | 0.00–0.05% |
| First-boot service CPU | 54.787 ms | 38.904–58.152 ms |
| First-boot service peak memory | 4.31 MiB | 4.18–4.35 MiB |
| Compact inventory | 3.651 ms | 3.413–3.953 ms |
| Compact without tools | 3.552 ms | 3.362–4.018 ms |
| Compact with diagnostics | 39.099 ms | 37.103–50.626 ms |

One busy tick in 6,005 across all three samples. Clean installed size
was 95.89 MiB after removing filesystem overhead. The booted measurement
disk showed 104.48 MiB used, including test instrumentation and runtime
state. The earlier baseline used 92.08 MiB installed
and 189.64 MiB median idle RAM. The security and Pilot additions changed
the workload. Three VM boots do not establish a speed improvement.

- The 38-check Pilot guest completed two CPU tasks using b10702 and
  the generated GGUF. The second took 412 ms to reach approval and
  347 ms from approval to completion with one inventory call. Both
  intervals include broker and polling overhead. The server and adapter
  shared a private namespace. The separate unsupported offload request
  produced zero actions and no answer.
- A simulated socket removal took 167 ms to revoke. A QEMU USB disconnect
  while the actual server waited for approval took 222 ms to the revoked
  state including the host control round trip. Both process trees were
  gone at the check. One event per transport, both within 3,000 ms.
- The persistent cycle completed all three boots without an unexpected
  error. End-to-end guest times were 42.39, 25.58 and 55.23 s. These
  include different storage and recovery operations on each boot.
  They do not measure raw startup latency.
- All 43 security checks passed. The first encrypted checkpoint of a
  256 MiB image used 91 MiB of unique ciphertext. The second added
  8 MiB, for 99 MiB total. The guest rechecked identical requests,
  retirement and zero remaining garbage. The deliberately invalid
  allocation in the second generation triggered a preflight refusal.
  Counts exclude metadata, active, temporary and retained volumes.
  This is a single synthetic workload with no general savings claim.

## Pinned CPU inference and repair, 2026-12-14 NZDT

On `0359a3f2`, four HVF vCPUs and 4 GiB RAM, the [Pilot
run](../STATUS.md) evaluated a [one-layer, deterministic test
vector](../../native/package/homestead-core/qa_gguf.py) with b10702.
Two tasks, three completions and one approved inventory call finished
without error. The second task took 426 ms from submission to the
approval request and 401 ms from approval through the tool call, second
completion, process cleanup and terminal state. These include polling
and service overhead. Different operations preclude a speed comparison.
The vector tests CPU execution and input dependence. It establishes
neither trained-model quality nor GPU performance. The socket and
virtual USB revocation observations were 165 and 166 ms respectively.

The same input's 42-check security run used 90 MiB of ciphertext objects
for the first 256 MiB image and 98 MiB for two generations. Repair of one
deliberately shortened block left the verified first-generation object
count unchanged. Exclusions are as in the checkpoint measurement below.

## Virtual revocation, 2026-12-14 NZDT

In the [23-check run](../STATUS.md) the simulated signing socket disconnect
took 114 ms to reach a revoked task and verified process-tree exit. A
separate QEMU USB hot-unplug took 170 ms including the host control
round trip. One event per transport, zero missed removals. Both met the
3,000 ms VM gate. These are different triggers, with no comparative
speed claim or inference about physical removal latency.

## Encrypted checkpoints, 2026-12-14 NZDT

The [security run](../STATUS.md) on `863a4a42` captured two generations
of a disposable 256 MiB LUKS image. The old copy path preallocated the
entire length for each distinct checkpoint. The new path stored 82 MiB
of encrypted blocks for the first generation and 89 MiB total for two
(7 MiB additional). Identical requests reused the same manifest. Retiring
the second generation after private preflight of the first returned the
block count to 82 MiB. These are verified unique 1 MiB objects, excluding
metadata, the active image, retained volumes and temporary restore copies.
The second generation included a deliberately invalid allocation. This
is one space measurement on a test workload, with zero unexpected failures,
and gives no representative compression ratio or latency speedup.

## Resident process, 2026-12-14 NZDT

One HVF Pilot suite on `a3967b0d` completed 29 checks without failure.
Two runs of a three-turn deterministic adapter each used one process.
The guest observed 100,000 µs per 100,000 µs on four virtual CPUs,
256 MiB, zero swap and a 12-task cap. One run had no visible render
nodes. The other had one of two virtual nodes. The socket revocation
took 164 ms and the virtual USB disconnect took 169 ms, including
polling and cleanup. No inference throughput is implied.

## Core baseline

[Consolidated acceptance](https://github.com/fanweiqi424/homestead-os/commit/54da5b2bc4d79f38ca352b79c54560fe5ea78805),
[measurement code](../../scripts/guest_benchmark.rs) and [ranges](../STATUS.md).
Three HVF boots on four virtual CPUs and 4 GiB RAM reached multi-user in
2.301 s median. Idle RAM was 189.64 MiB median. Installed files occupied
92.08 MiB excluding ext4 overhead. Use the same profile to compare changes.

## Host workflow, 2026-12-13

Measured before and after on the same checkout at `d32c7f7` with the pending
security and verified boot tests. Each sample ran 22 workflow tests, three
boot verifier tests and 15 archived hardware tests. No failures or skips.
Only the verbose unittest success records changed presentation.

| Three runs per mode | Completed tests per run | Output bytes | Output tokens | Sum of suite times, median and range |
| --- | ---: | ---: | ---: | --- |
| Original verbose | 40 | 5,881 | 1,256 | 1.124 s (1.116–1.159) |
| Local helper | 40 | 83 | 33 | 1.537 s (1.139–1.591) |

This saved 1,223 tokens per successful run (97.4%) in this sample.
No speedup is established. The groups ran in sequence and timings varied.
The counts cover ASCII test output only. Session reasoning, messages, tool
calls and billing are outside the measurement. No claim about total API
cost follows from it.

Reproduce with `python3 tools/dev/check.py --full` and `python3 tools/dev/check.py`.
For a paired count, add `--count PATH` without `--full`. The [counter](../../tools/dev/reporting.py)
checks the public [o200k_base rank data](https://openaipublic.blob.core.windows.net/encodings/o200k_base.tiktoken)
against the [published digest and token boundaries](https://github.com/openai/tiktoken/blob/main/tiktoken_ext/openai_public.py).
It counts both presentations from one run and declines unsupported input.
The data file is optional and stays outside Git.
