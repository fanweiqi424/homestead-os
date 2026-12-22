"""Minimal report for host rejection tests only. No acceptance artifacts."""
import math


def measurements(host):
    def qualification(pin):
        case = pin["cases"][pin["benchmark"]]["input"]
        shape = dict(length=len(case["x"])) if "x" in case else case
        return dict(binary_sha256=pin["binary_sha256"], archive_sha256=pin["archive_sha256"],
                    binary_bytes=pin["binary_bytes"], added_bytes=210000,
                    build=dict(peak_bytes=65536, elapsed_us=500, staged_bytes=1000000),
                    benchmark=dict(cases=len(pin["cases"]), errors=0, iterations=256,
                                   samples_ns=[1000]*7, peak_bytes=8096, **shape))

    def group(count):
        return dict(count=count,total_ns=1000,service_ns=800,worker_ns=300,direct_ns=110,peak_bytes=4096)

    dot = qualification(host.DOT_QA)
    dot.update(grouped=group(len(host.DOT_QA["cases"])),
               results=[dict(length=len(c["input"]["x"]),decimal=c["expected"]) for c in host.DOT_QA["cases"]])
    pair = host.FORGE_QA["cases"][host.FORGE_QA["benchmark"]]["input"]
    return qualification(host.FORGE_QA) | dict(
        result=str(math.comb(pair["n"], pair["k"])), direct_ns=[10]*11, worker_ns=[25]*11,
        service_ns=[135]*11, total_ns=[200]*11, peaks=[4096]*11, grouped=group(11),
        cancel_us=123, store_bytes=[9000,210000,510000], dot=dot)
