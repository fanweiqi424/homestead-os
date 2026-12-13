# Measurements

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
