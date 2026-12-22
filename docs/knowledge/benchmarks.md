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
| `9b5fcb1b`, three boots | 202.191 (177.729–233.231) | 2246.301 | 208.198 | 2.109 | 52.83 | 10.30× |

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
The final pair restores the original 20 ms bounded wait.

## Two reviewed components, 2026-12-22 NZDT

The [final matrix](../STATUS.md) used four HVF vCPUs, 4096 MiB and no NIC.
On each boot, eleven individual requests for C(512,256) and a single
eleven-item request produced identical results. The 33 singles and 33
grouped answers had zero errors. The three paired time ratios were
9.23–11.05×. Median grouped time per answer was 18.927 ms. The intervals
overlap the previous run with pidfd. No change in speed can be attributed
to removing it.

The OpenBLAS requests each contained six different integer vector pairs
of lengths 1, 3, 1, 16, 17 and 64. All 18 measured answers matched both
the guest integer calculation and an independent host sum. The grouped
rate was 30.73 results/s (25.89–31.94). No matched single-call control
was recorded for this broker workload. The separate kernel comparison
below measures only computation on prepared input.

| Per-request interval, median ms (range) | GMP, eleven answers | OpenBLAS, six answers |
| --- | ---: | ---: |
| End to end | 208.198 (205.080–243.451) | 195.235 (187.851–231.729) |
| Broker outside service | 30.830 (27.936–35.288) | 26.480 (25.769–29.048) |
| Service outside worker | 167.328 (154.481–197.561) | 154.431 (150.267–193.006) |
| Worker outside child interval | 12.952 (11.223–13.077) | 10.751 (10.671–10.802) |
| Child launch, computation and result handling | 2.109 (1.710–2.234) | 1.085 (1.064–1.442) |

The [summarizer](../../scripts/summarize.py) subtracts nested intervals
within each request before aggregating. Medians need not add up. The
transient service outside the worker dominated both workloads, taking
75–83% of grouped wall time. The measurements do not isolate an individual
systemd, filesystem or scheduling cost.

### Qualification and storage

One warm-up preceded seven batches per boot and component. Each child
ran the selected operation 256 times and emitted its final answer. All
21 timed batches per component passed, 5,376 calls each. Rates include
process overhead and one conversion per batch. The workloads differ from
the broker requests and from each other.

| Measurement | GMP C(512,256) | OpenBLAS dot, length 64 |
| --- | ---: | ---: |
| Batch median ms (range) | 16.172 (15.738–16.936) | 1.101 (0.943–1.367) |
| Median calls/s (range) | 15,829 (15,115–16,266) | 232,477 (187,290–271,560) |
| Build service median ms (range) | 2516.846 (2485.999–2586.375) | 276.248 (266.716–279.774) |
| Build peak bytes, maximum | 42,188,800 | 9,859,072 |
| Temporary inputs, bytes | 127,272,762 | 127,112,224 |
| Pinned executable, bytes | 30,776 | 14,368 |
| Additional runtime graph, bytes | 202,688 | 25,742 |

Graph sizes include the signed source and notices. Temporary inputs
include the same projected compiler. Neither graph installs the SDK.
The three compiler cancellations took 243–275 ms, median 253 ms.

### Cost on pristine Core

Compare the same [benchmark](../../scripts/guest_benchmark.rs) on
`vm-1797810928018205000` and `vm-1797936341617210000`. Each ran three
boots with seven services, no resident Core manager and one busy tick
in 6,000 and 6,005 ticks respectively. Each operation had one warm-up
and eleven timed calls per boot, 132 measured calls per build, zero errors.

| Median (range) or fixed size | Before Forge, `7130d3a8` | Final, `9b5fcb1b` |
| --- | ---: | ---: |
| Clean installed bytes | 100,548,608 | 101,126,144 |
| Six installed commands, bytes | 4,450,240 | 4,974,544 |
| Multi-user entry, s | 2.304 (2.264–2.423) | 2.278 (2.258–2.290) |
| Idle RAM, KiB | 198,616 (197,648–199,840) | 200,172 (198,196–201,228) |
| First-boot service peak, bytes | 4,444,160 (4,378,624–4,452,352) | 4,964,352 (4,841,472–5,189,632) |
| Inventory, µs | 3,676 (3,448–12,411) | 3,644 (3,469–4,129) |
| Without tools, µs | 3,598 (3,490–3,841) | 3,639 (3,361–3,927) |
| With diagnostics, µs | 39,913 (38,106–46,377) | 41,270 (38,021–48,018) |
| Verified capabilities, µs | 8,757 (8,342–10,142) | 8,883 (8,331–9,433) |

Installed size increased 564 KiB (0.57%). The manager grew from 821,576 to
1,259,864 bytes. The collector stayed at 616,760 bytes. The first-boot peak
rose by 520,192 bytes at the median. Boot, idle memory and query ranges
overlap. Three virtual boots do not establish a change in steady-state speed.

### OpenBLAS kernel control, 2026-12-23 NZDT

Two three-boot [comparison runs](../BUILD.md) used that same
pair and the same test executable. Both implementations received the same
preloaded, contiguous binary64 vectors. The [C driver](../../tests/forge_compare.c)
calls either the reviewed x86-64 `ddot.c` or a plain scalar loop built
with the same Core2 flags. It checks every result against an integer sum.
The [host](../../scripts/forge_compare.py) also checked the 256 successive
prefixes of a deterministic signed 16-bit vector pair on every boot.
All 1,536 prefix answers matched.

Each boot warmed both implementations, then alternated which ran first
in eight pairs of 65,536 calls at each length. Each row covers 48 pairs
and 3,145,728 measured calls per implementation, with zero mismatches.
Times are batch wall time divided by completed calls. Ratios use the
scalar time divided by OpenBLAS time within each pair.

| Length | Scalar ns/call, median (range) | OpenBLAS ns/call, median (range) | Median paired ratio (range) | OpenBLAS faster |
| ---: | ---: | ---: | ---: | ---: |
| 64 | 66.85 (65.47–79.58) | 37.66 (36.64–110.08) | 1.79× (0.72–2.00) | 47/48 |
| 256 | 369.17 (361.66–401.52) | 136.29 (133.76–154.86) | 2.71× (2.38–2.95) | 48/48 |

The length-64 reversal is included. The two three-boot median ratios
were 1.77× and 1.79× at 64, and 2.71× and 2.70× at 256. These are
warm, single-threaded VM measurements. They exclude vector preparation,
argument parsing, process startup and broker costs. They establish no
speedup for a whole task or for other processors and floating-point inputs.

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
