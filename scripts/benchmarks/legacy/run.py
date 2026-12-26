"""Process helpers for the Python specialty runners launched by the wrapper."""
import hashlib
import os
import signal
import subprocess
import time


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def command(args, timeout=300, env=None, origin=None):
    start = time.perf_counter()
    try:
        process = subprocess.Popen(args, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                   env=env, start_new_session=os.name != "nt")
    except OSError as error:
        return {"exit": None, "launch_error": str(error), "seconds": time.perf_counter() - start,
                "stdout": "", "stderr": str(error)}
    launched = time.perf_counter()
    try:
        out, err = process.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        if os.name == "nt":
            subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                           capture_output=True, check=False)
        else:
            os.killpg(process.pid, signal.SIGKILL)
        out, err = process.communicate()
        return {"exit": None, "timeout": True, "seconds": time.perf_counter() - start,
                "stdout": out.decode(errors="replace"), "stderr": err.decode(errors="replace")}
    return {"exit": process.returncode, "seconds": time.perf_counter() - start,
            "launch_seconds": launched - start,
            "origin_to_launch_seconds": launched - origin if origin is not None else None,
            "stdout": out.decode(errors="replace"), "stderr": err.decode(errors="replace")}
