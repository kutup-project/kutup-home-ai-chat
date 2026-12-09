#!/usr/bin/env python3
"""
kutup-sandbox: Minimal, stateless, bearer-authenticated HTTP runner for kutup-home-ai-chat.

Executes untrusted Python or bash code inside an isolated Docker container backed by gVisor
(`--runtime=runsc`), with:
  - --network=none (zero LAN or internet access)
  - --read-only rootfs, --cap-drop=ALL, --security-opt=no-new-privileges
  - cgroups memory/CPU/PID limits and hard wall-clock timeout
  - clean-slate per-run workspace (input files copied in, new/modified files returned)
  - zero secrets or host credentials inside the container
"""

import base64
import hashlib
import hmac
import json
import os
import shutil
import subprocess
import tempfile
import threading
import time
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

LISTEN_HOST = os.environ.get("SANDBOX_HOST", "0.0.0.0")
LISTEN_PORT = int(os.environ.get("SANDBOX_PORT", "8099"))
API_KEY = os.environ.get("SANDBOX_API_KEY", "").strip()
WORKER_IMAGE = os.environ.get("SANDBOX_IMAGE", "kutup-sandbox-worker:latest")
OFFICE_IMAGE = os.environ.get("SANDBOX_OFFICE_IMAGE", "kutup-sandbox-office:latest")
DOCKER_RUNTIME = os.environ.get("SANDBOX_RUNTIME", "runsc")
MAX_CONCURRENT = int(os.environ.get("SANDBOX_MAX_CONCURRENT", "4"))
MEMORY_LIMIT = os.environ.get("SANDBOX_MEMORY", "384m")
OFFICE_MEMORY_LIMIT = os.environ.get("SANDBOX_OFFICE_MEMORY", "640m")
CPU_LIMIT = os.environ.get("SANDBOX_CPUS", "1.0")
PIDS_LIMIT = os.environ.get("SANDBOX_PIDS", "128")
DEFAULT_TIMEOUT = int(os.environ.get("SANDBOX_TIMEOUT", "30"))
MAX_TIMEOUT = int(os.environ.get("SANDBOX_MAX_TIMEOUT", "90"))
MAX_OUTPUT_BYTES = 64 * 1024
MAX_RETURN_FILES = 20
MAX_RETURN_FILE_BYTES = 50 * 1024 * 1024
MAX_REQUEST_BYTES = 60 * 1024 * 1024

RUN_SEM = threading.Semaphore(MAX_CONCURRENT)
CONVERT_SEM = threading.Semaphore(1)
ALLOWED_CONVERT_TARGETS = {"pdf", "docx", "xlsx", "pptx", "odt", "txt"}


def sanitize_filename(raw: str) -> str | None:
    base = Path(raw.strip()).name
    if not base or base in (".", "..") or base.startswith("."):
        return None
    if "/" in base or "\\" in base or "\x00" in base:
        return None
    return base[:180]


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def run_in_sandbox(payload: dict) -> dict:
    language = str(payload.get("language", "python")).strip().lower()
    if language not in ("python", "bash"):
        raise ValueError("language must be 'python' or 'bash'")
    code = payload.get("code")
    if not isinstance(code, str) or not code.strip():
        raise ValueError("code must be a non-empty string")
    timeout = int(payload.get("timeout_secs", DEFAULT_TIMEOUT))
    timeout = max(1, min(timeout, MAX_TIMEOUT))
    in_files = payload.get("files") or []
    if not isinstance(in_files, list):
        raise ValueError("files must be a list")

    workdir = Path(tempfile.mkdtemp(prefix="kutup-sbx-"))
    os.chmod(workdir, 0o777)
    container_name = f"kutup-sbx-{uuid.uuid4().hex[:12]}"
    input_hashes: dict[str, str] = {}

    try:
        for item in in_files:
            name = sanitize_filename(str(item.get("name", "")))
            if not name:
                continue
            raw = base64.b64decode(item.get("content_b64", ""), validate=True)
            dest = workdir / name
            dest.write_bytes(raw)
            os.chmod(dest, 0o666)
            input_hashes[name] = sha256_bytes(raw)

        script_name = ".kutup_run.py" if language == "python" else ".kutup_run.sh"
        script_path = workdir / script_name
        script_path.write_text(code, encoding="utf-8")
        os.chmod(script_path, 0o644)

        cmd = [
            "docker", "run", "--rm",
            "--name", container_name,
            "--network=none",
            "--user", "1000:1000",
            "--read-only",
            "--tmpfs", "/tmp:rw,nosuid,nodev,size=256m",
            "--memory", MEMORY_LIMIT,
            "--memory-swap", MEMORY_LIMIT,
            "--cpus", CPU_LIMIT,
            "--pids-limit", PIDS_LIMIT,
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "-v", f"{workdir}:/work:rw",
            "-w", "/work",
        ]
        if DOCKER_RUNTIME:
            cmd.extend(["--runtime", DOCKER_RUNTIME])
        cmd.append(WORKER_IMAGE)
        if language == "python":
            cmd.extend(["python3", f"/work/{script_name}"])
        else:
            cmd.extend(["bash", f"/work/{script_name}"])

        t0 = time.monotonic()
        timed_out = False
        with RUN_SEM:
            try:
                proc = subprocess.run(
                    cmd,
                    stdout=subprocess.PIPE,
                    stderr=subprocess.PIPE,
                    timeout=timeout,
                )
                exit_code = proc.returncode
                stdout = proc.stdout[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
                stderr = proc.stderr[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
            except subprocess.TimeoutExpired as exc:
                timed_out = True
                exit_code = 124
                subprocess.run(["docker", "rm", "-f", container_name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                stdout = (exc.stdout or b"")[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
                stderr = (exc.stderr or b"")[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
        duration_ms = int((time.monotonic() - t0) * 1000)

        out_files = []
        for entry in sorted(workdir.iterdir(), key=lambda p: p.name):
            if not entry.is_file() or entry.name.startswith("."):
                continue
            size = entry.stat().st_size
            if size == 0 or size > MAX_RETURN_FILE_BYTES:
                continue
            data = entry.read_bytes()
            if input_hashes.get(entry.name) == sha256_bytes(data):
                continue
            out_files.append({
                "name": entry.name,
                "size_bytes": size,
                "content_b64": base64.b64encode(data).decode("ascii"),
            })
            if len(out_files) >= MAX_RETURN_FILES:
                break

        return {
            "ok": (exit_code == 0 and not timed_out),
            "exit_code": exit_code,
            "timed_out": timed_out,
            "duration_ms": duration_ms,
            "stdout": stdout,
            "stderr": stderr,
            "files": out_files,
        }
    finally:
        shutil.rmtree(workdir, ignore_errors=True)


def convert_document(payload: dict) -> dict:
    name = sanitize_filename(str(payload.get("name", "")))
    if not name:
        raise ValueError("invalid or missing file name")
    to = str(payload.get("to", "pdf")).strip().lower()
    if to not in ALLOWED_CONVERT_TARGETS:
        raise ValueError(f"unsupported target format: {to}")
    raw = base64.b64decode(payload.get("content_b64", ""), validate=True)
    if not raw:
        raise ValueError("empty input file")

    workdir = Path(tempfile.mkdtemp(prefix="kutup-conv-"))
    os.chmod(workdir, 0o777)
    container_name = f"kutup-conv-{uuid.uuid4().hex[:12]}"
    try:
        src = workdir / name
        src.write_bytes(raw)
        os.chmod(src, 0o666)
        in_hash = sha256_bytes(raw)

        cmd = [
            "docker", "run", "--rm",
            "--name", container_name,
            "--network=none",
            "--user", "1000:1000",
            "--read-only",
            "--tmpfs", "/tmp:rw,nosuid,nodev,size=256m",
            "--memory", OFFICE_MEMORY_LIMIT,
            "--memory-swap", OFFICE_MEMORY_LIMIT,
            "--cpus", "1.5",
            "--pids-limit", PIDS_LIMIT,
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "-v", f"{workdir}:/work:rw",
            "-w", "/work",
        ]
        if DOCKER_RUNTIME:
            cmd.extend(["--runtime", DOCKER_RUNTIME])
        cmd.extend([
            OFFICE_IMAGE,
            "soffice", "--headless", "--norestore", "--nolockcheck",
            "--convert-to", to,
            "--outdir", "/work",
            f"/work/{name}",
        ])

        t0 = time.monotonic()
        timed_out = False
        with CONVERT_SEM:
            try:
                proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=60)
                exit_code = proc.returncode
                stdout = proc.stdout[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
                stderr = proc.stderr[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
            except subprocess.TimeoutExpired as exc:
                timed_out = True
                exit_code = 124
                subprocess.run(["docker", "rm", "-f", container_name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
                stdout = (exc.stdout or b"")[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
                stderr = (exc.stderr or b"")[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
        duration_ms = int((time.monotonic() - t0) * 1000)

        out_files = []
        for entry in sorted(workdir.iterdir(), key=lambda p: p.name):
            if not entry.is_file() or entry.name.startswith("."):
                continue
            if entry.name == name and sha256_bytes(entry.read_bytes()) == in_hash:
                continue
            size = entry.stat().st_size
            if size == 0 or size > MAX_RETURN_FILE_BYTES:
                continue
            data = entry.read_bytes()
            out_files.append({
                "name": entry.name,
                "size_bytes": size,
                "content_b64": base64.b64encode(data).decode("ascii"),
            })
        return {
            "ok": (exit_code == 0 and not timed_out and len(out_files) > 0),
            "exit_code": exit_code,
            "timed_out": timed_out,
            "duration_ms": duration_ms,
            "stdout": stdout,
            "stderr": stderr,
            "files": out_files,
        }
    finally:
        shutil.rmtree(workdir, ignore_errors=True)


class Handler(BaseHTTPRequestHandler):
    def log_message(self, fmt: str, *args) -> None:
        print(f"[kutup-sandbox] {self.address_string()} - {fmt % args}", flush=True)

    def _send_json(self, status: int, body: dict) -> None:
        raw = json.dumps(body).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(raw)))
        self.end_headers()
        self.wfile.write(raw)

    def _check_auth(self) -> bool:
        if not API_KEY:
            return True
        auth = self.headers.get("Authorization", "")
        expected = f"Bearer {API_KEY}"
        return hmac.compare_digest(auth, expected)

    def do_GET(self) -> None:
        if self.path == "/healthz":
            self._send_json(200, {
                "ok": True,
                "runtime": DOCKER_RUNTIME,
                "image": WORKER_IMAGE,
                "office_image": OFFICE_IMAGE,
                "max_concurrent": MAX_CONCURRENT,
            })
            return
        self._send_json(404, {"error": "not found"})

    def do_POST(self) -> None:
        if self.path not in ("/run", "/convert"):
            self._send_json(404, {"error": "not found"})
            return
        if not self._check_auth():
            self._send_json(401, {"error": "unauthorized"})
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            self._send_json(400, {"error": "invalid content-length"})
            return
        if length <= 0 or length > MAX_REQUEST_BYTES:
            self._send_json(413, {"error": "payload too large or empty"})
            return
        try:
            raw = self.rfile.read(length)
            payload = json.loads(raw.decode("utf-8"))
            result = run_in_sandbox(payload) if self.path == "/run" else convert_document(payload)
            self._send_json(200, result)
        except ValueError as exc:
            self._send_json(400, {"error": str(exc)})
        except Exception as exc:
            self._send_json(500, {"error": f"sandbox execution failed: {exc}"})


if __name__ == "__main__":
    srv = ThreadingHTTPServer((LISTEN_HOST, LISTEN_PORT), Handler)
    print(
        f"[kutup-sandbox] listening on {LISTEN_HOST}:{LISTEN_PORT} runtime={DOCKER_RUNTIME} image={WORKER_IMAGE}",
        flush=True,
    )
    srv.serve_forever()
