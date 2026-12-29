"""Run a bounded, deterministic CLI sweep; the producer never stores the corpus in memory."""
import json
import statistics
import subprocess
import sys
import tempfile
import time

import psutil


def measure(file, size, jobs):
    file.seek(0)
    proc = subprocess.Popen(
        [sys.argv[1], "analyze", "--select", "metrics,refs,l2,occurrences", "--stats",
         "--input-format", "jsonl", "--format", "arrow", "--jobs", str(jobs),
         "--batch-size", str(size)],
        stdin=file, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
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
with tempfile.TemporaryFile() as source:
    for _ in range(64):
        source.write(ROW * 1024)
    source.flush()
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
