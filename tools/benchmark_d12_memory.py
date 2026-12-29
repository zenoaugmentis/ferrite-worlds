"""Benchmark D12 population memory usage on Windows (test process only).

Builds the ferrite-server lib test binary with cargo (offline, release,
--no-run, JSON messages), finds the compiler-artifact executable, then runs
the ``world::generator::populate::tests::benchmark_population_windows`` test
directly and samples its working set via the Windows process API while it
runs.  Reports the OS peak working set and the maximum sampled private usage
for the test process only (not cargo), and requires the test to pass.

Stdlib only.  Windows only.
"""
import ctypes
import json
import os
import subprocess
import sys
import time
from ctypes import wintypes
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SERVER = ROOT / "crates" / "ferrite-server"
TEST_FILTER = "world::generator::populate::tests::benchmark_population_windows"
if os.name != "nt":
    raise SystemExit("this benchmark is Windows-only")
# --- Windows process API ---------------------------------------------------
PROCESS_QUERY_INFORMATION = 0x0400
PROCESS_VM_READ = 0x0010
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
psapi = ctypes.WinDLL("psapi", use_last_error=True)

kernel32.OpenProcess.restype = wintypes.HANDLE
kernel32.OpenProcess.argtypes = [
    wintypes.DWORD,  # dwDesiredAccess
    wintypes.BOOL,   # bInheritHandle
    wintypes.DWORD,  # dwProcessId
]
kernel32.CloseHandle.restype = wintypes.BOOL
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]

# PROCESS_MEMORY_COUNTERS_EX with correctly sized SIZE_T fields (64-bit).
class PROCESS_MEMORY_COUNTERS_EX(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD),
        ("PageFaultCount", wintypes.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
        ("PrivateUsage", ctypes.c_size_t),
    ]

psapi.GetProcessMemoryInfo.restype = wintypes.BOOL
psapi.GetProcessMemoryInfo.argtypes = [
    wintypes.HANDLE,
    ctypes.POINTER(PROCESS_MEMORY_COUNTERS_EX),
    wintypes.DWORD,
]


def sample_memory(pid):
    """Return (peak_working_set, private_usage) bytes for a live process."""
    handle = kernel32.OpenProcess(
        PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, False, pid
    )
    if not handle:
        raise OSError(
            f"OpenProcess failed for pid {pid}: "
            f"{ctypes.get_last_error()}"
        )
    try:
        counters = PROCESS_MEMORY_COUNTERS_EX()
        counters.cb = ctypes.sizeof(PROCESS_MEMORY_COUNTERS_EX)
        if not psapi.GetProcessMemoryInfo(handle, ctypes.byref(counters), counters.cb):
            raise OSError(
                f"GetProcessMemoryInfo failed for pid {pid}: "
                f"{ctypes.get_last_error()}"
            )
        return counters.PeakWorkingSetSize, counters.PrivateUsage
    finally:
        kernel32.CloseHandle(handle)


def find_test_executable():
    """Run cargo --no-run with JSON messages and return the lib test exe path."""
    cmd = [
        "cargo", "test", "--offline", "--release",
        "-p", "ferrite-server", "--lib", "--no-run",
        "--message-format=json",
    ]
    proc = subprocess.run(
        cmd, cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True
    )
    if proc.returncode != 0:
        raise RuntimeError(
            f"cargo --no-run failed ({proc.returncode}):\n{proc.stderr}"
        )
    executable = None
    for line in proc.stdout.splitlines():
        line = line.strip()
        if not line:
            continue
        try:
            message = json.loads(line)
        except json.JSONDecodeError:
            continue
        if message.get("reason") != "compiler-artifact":
            continue
        target = message.get("target") or {}
        if target.get("kind") != ["lib"]:
            continue
        executable = message.get("executable")
        if executable:
            break
    if not executable:
        raise RuntimeError(
            "no compiler-artifact executable found for the lib test binary"
        )
    return Path(executable)


def main():
    executable = find_test_executable()
    print(f"test executable: {executable}", flush=True)

    proc = subprocess.Popen(
        [str(executable), TEST_FILTER, "--exact", "--ignored", "--nocapture"],
        cwd=SERVER,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
    )

    max_private = 0
    peak_working_set = 0
    poll_interval = 0.020  # 20 ms

    # Poll while the process is alive; drain output at the end.
    while proc.poll() is None:
        try:
            peak, private = sample_memory(proc.pid)
        except OSError:
            # Process may have exited between poll() and OpenProcess.
            break
        peak_working_set = max(peak_working_set, peak)
        max_private = max(max_private, private)
        time.sleep(poll_interval)

    # Final sample in case the process exited just before the last poll.
    try:
        peak, private = sample_memory(proc.pid)
        peak_working_set = max(peak_working_set, peak)
        max_private = max(max_private, private)
    except OSError:
        pass

    output = proc.stdout.read()
    print(output, end="", flush=True)

    returncode = proc.wait()
    if returncode != 0:
        raise RuntimeError(f"test process exited with code {returncode}")

    if "1 passed" not in output:
        raise RuntimeError("test did not report '1 passed'")

    if peak_working_set <= 0 or max_private <= 0:
        raise RuntimeError("no valid process memory samples")
    peak_mib = peak_working_set / (1024 * 1024)
    private_mib = max_private / (1024 * 1024)
    print(f"OS PeakWorkingSetSize: {peak_mib:.2f} MiB", flush=True)
    print(f"max sampled PrivateUsage: {private_mib:.2f} MiB", flush=True)


if __name__ == "__main__":
    main()
