"""Run a bounded, deterministic CLI sweep; the producer never stores the corpus in memory."""
import json
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

import psutil


def measure(file, size, jobs, fields="metrics,refs,l2,occurrences", fmt="arrow",
            output=subprocess.DEVNULL):
    file.seek(0)
    proc = subprocess.Popen(
        [sys.argv[1], "analyze", "--select", fields, "--stats",
         "--input-format", "jsonl", "--format", fmt, "--jobs", str(jobs),
         "--batch-size", str(size)],
        stdin=file, stdout=output, stderr=subprocess.PIPE,
    )
    monitor = psutil.Process(proc.pid)
    peak = 0
    while proc.poll() is None:
        try:
            peak = max(peak, monitor.memory_info().rss)
        except psutil.NoSuchProcess:
            break
        time.sleep(0.005)
    err = proc.communicate()[1]
    assert proc.returncode == 0, err
    stats = json.loads(err)
    assert stats["rows"] == stats["valid"] == file.tell() // len(ROW)
    return stats["rows_per_second"], peak / 2**20


ROW = b'{"dax":"VAR x = SUM(Sales[Amount]) RETURN IF(x > 4, x * 1.25, [Fallback])"}\n'


def costs(source):
    binary = Path(sys.argv[1]).resolve()
    print("binary_bytes", binary.stat().st_size)
    for args in (["--help"], ["check", "--quiet", "-e", "1"],
                 ["context", "--offset", "5", "-e", "F(1, "],
                 ["rename", "--offset", "4", "--to", "amount", "-e", "VAR x=1 RETURN x"]):
        samples = []
        for _ in range(21):
            start = time.perf_counter()
            subprocess.run([binary, *args], check=True, stdout=subprocess.DEVNULL,
                           stderr=subprocess.DEVNULL)
            samples.append((time.perf_counter() - start) * 1000)
        print(args[0], "median_ms", round(statistics.median(samples[1:]), 2))
    print("fields format median_rows/s max_sampled_rss_MiB output_bytes")
    for fields in ("calls", "metrics,refs,l2,occurrences"):
        for fmt in ("arrow", "jsonl"):
            samples = []
            sizes = set()
            for _ in range(3):
                with tempfile.TemporaryFile() as output:
                    samples.append(measure(source, 1024, 4, fields, fmt, output))
                    sizes.add(output.seek(0, 2))
            assert len(sizes) == 1 and 0 not in sizes
            rates, peaks = zip(*samples)
            print(fields, fmt, round(statistics.median(rates)), round(max(peaks), 1), sizes.pop())


with tempfile.TemporaryFile() as source:
    for _ in range(64):
        source.write(ROW * 1024)
    source.flush()
    if sys.argv[2:] == ["--costs"]:
        costs(source)
        sys.exit(0)
    print("rows jobs batch_size median_rows/s max_sampled_rss_MiB")
    for jobs in (1, 2, 4):
        for size in (512, 1024, 4096):
            rates, peaks = zip(*(measure(source, size, jobs) for _ in range(3)))
            print(65536, jobs, size, round(statistics.median(rates)), round(max(peaks), 1), flush=True)
    source.seek(0, 2)
    for _ in range(448):
        source.write(ROW * 1024)
    source.flush()
    rate, peak = measure(source, 1024, 4)
    print(524288, 4, 1024, round(rate), round(peak, 1))
