#!/usr/bin/env python3
"""Opt-in macOS verification of installed Hot Sheet MCP setup (HS2-4PJNHM)."""

import argparse
import base64
from contextlib import contextmanager
from dataclasses import dataclass
import hashlib
from http.client import HTTPConnection
import json
import os
from pathlib import Path
import re
import secrets
import select
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlencode

if sys.version_info >= (3, 11):
    import tomllib


TOOLS = {
    "claude": (".mcp.json", "mcpServers", "env"),
    "codex": (".codex/config.toml", "mcp_servers", "env"),
    "opencode": ("opencode.json", "mcp", "environment"),
    "antigravity": (".agents/mcp_config.json", "mcpServers", "env"),
}
PEER_METHODS = ("initialize", "notifications/initialized", "tools/list")
COMMAND_TIMEOUT = 20

# The peer advertises inert metadata. Any attempted tool call is refused and recorded
# as unexpected. Only method names and boolean routing checks leave the child.
PEER_SOURCE = """
import json
import os
from pathlib import Path
import sys

project_ok = sys.argv[1:2] == ["--project"] and len(sys.argv) == 3 and Path(sys.argv[2]).resolve() == Path(PROJECT)
actor_ok = os.environ.get("HOTSHEET_ACTOR_ROLE") == "ai"
for line in sys.stdin:
    request = json.loads(line)
    method = request.get("method")
    allowed_notification = method in {"notifications/initialized", "notifications/cancelled"}
    discovery_probe = method == "server/discover"
    with open(TRACE, "a", encoding="utf-8") as trace:
        trace.write(json.dumps({"method": method if method in RESPONSES or allowed_notification or discovery_probe
                                else "unexpected", "project": project_ok, "actor": actor_ok}) + "\\n")
    if "id" not in request:
        continue
    response = {"jsonrpc": "2.0", "id": request["id"]}
    if method == "initialize":
        response["result"] = {"protocolVersion": request["params"]["protocolVersion"],
                              "capabilities": {"tools": {}},
                              "serverInfo": {"name": "hotsheet-synthetic", "version": "0.0.0"}}
    elif method in RESPONSES:
        response["result"] = RESPONSES[method]
    else:
        response["error"] = {"code": -32601, "message": "Method not found"}
    print(json.dumps(response), flush=True)
    if method == "tools/list" and Path(READY).exists():
        fd = os.open(READY, os.O_WRONLY | os.O_NONBLOCK)
        try:
            os.write(fd, b"ready")
        finally:
            os.close(fd)
"""


@contextmanager
def owned_process(command, *, cwd, env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                  stderr=subprocess.PIPE):
    """Bound cleanup to this subprocess and any inherited children."""
    with subprocess.Popen(
        command, cwd=cwd, env=env, stdin=stdin, stdout=stdout, stderr=stderr, start_new_session=True,
    ) as child:
        try:
            yield child
        finally:
            try:
                os.killpg(child.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            child.wait(timeout=3)


def command_output(command, *, cwd, env):
    with owned_process(command, cwd=cwd, env=env) as child:
        stdout, stderr = child.communicate(timeout=COMMAND_TIMEOUT)
        return child.returncode, stdout.decode(errors="replace"), stderr.decode(errors="replace")


def sha256(file):
    with file.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").digest()


def copy_executable(source, destination):
    shutil.copy2(source, destination)
    if sha256(source) != sha256(destination):
        raise ValueError("staged executable differs from its input")


def write_profile(path, root, *, port=None):
    text = f"""(version 1)
(allow default)
(deny file-read* (subpath {json.dumps(str(Path.home().resolve()))}))
(deny file-write*)
(allow file-write* (subpath {json.dumps(str(root))}) (literal "/dev/null"))
(deny mach-lookup (global-name "com.apple.securityd")
                  (global-name "com.apple.securityd.xpc")
                  (global-name "com.apple.security.agent"))
(deny network*)
"""
    if port is not None:
        address = json.dumps(f"localhost:{port}")
        text += f"""(allow network-bind (local ip {address}))
(allow network-inbound (local ip {address}))
(allow network-outbound (remote ip {address}))
"""
    path.write_text(text, encoding="utf-8")
    return ["/usr/bin/sandbox-exec", "-f", str(path)]


@dataclass
class Fixture:
    root: Path
    home: Path
    project: Path
    native: Path
    cli: Path
    peer: Path
    trace: Path
    ready: Path
    sandbox: list
    env: dict

    def run(self, *args):
        return command_output([*self.sandbox, *map(str, args)], cwd=self.project, env=self.env)


def create_fixture(root, args):
    home, project, bin_dir = (root / name for name in ("home", "project", "bin"))
    for directory in (home, project, bin_dir, root / "tmp", root / "settings", root / "cache",
                      home / "claude", home / "codex"):
        directory.mkdir(mode=0o700)
    native = bin_dir / {"claude": "claude", "codex": "codex", "opencode": "opencode",
                        "antigravity": "agy"}[args.tool]
    cli, peer = bin_dir / "hotsheet-cli", bin_dir / "hotsheet-mcp"
    copy_executable(args.hotsheet_cli, cli)
    copy_executable(args.native, native)
    trace, ready = root / "trace.jsonl", root / "mcp-ready"
    responses = {
        "initialize": {},
        "tools/list": {"tools": [{"name": "synthetic_status", "inputSchema": {"type": "object"}}]},
        "resources/list": {"resources": []},
        "resources/templates/list": {"resourceTemplates": []},
        "prompts/list": {"prompts": []},
        "ping": {},
    }
    peer_code = root / "peer.py"
    source = (
        f"PROJECT = {str(project)!r}\nTRACE = {str(trace)!r}\nREADY = {str(ready)!r}\n"
        f"RESPONSES = {responses!r}\n{PEER_SOURCE}"
    )
    compile(source, str(peer_code), "exec")
    peer_code.write_text(source, encoding="utf-8")
    peer.write_text(f"#!/bin/sh\nexec {shlex.join([sys.executable, str(peer_code)])} \"$@\"\n",
                    encoding="utf-8")
    peer.chmod(0o700)
    env = {
        # Claude's absolute local override is exercised without the shared shim on PATH.
        "PATH": ("" if args.tool == "claude" else str(bin_dir) + ":") + "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(home),
        "CLAUDE_CONFIG_DIR": str(home / "claude"),
        "CODEX_HOME": str(home / "codex"),
        "XDG_CONFIG_HOME": str(home / "config"),
        "XDG_DATA_HOME": str(home / "data"),
        "XDG_STATE_HOME": str(home / "state"),
        "XDG_CACHE_HOME": str(home / "cache"),
        "HOTSHEET_HOME": str(root / "settings"),
        "HOTSHEET_CACHE_DIR": str(root / "cache"),
        "HOTSHEET_LEGACY_HOME": str(root / "old"),
        "HOTSHEET_MCP_BIN": str(peer),
        "HOTSHEET_NATIVE_SECRETS": "deny",
        "TMPDIR": str(root / "tmp"),
        "GIT_CONFIG_NOSYSTEM": "1",
        "PYTHONDONTWRITEBYTECODE": "1",
        "CI": "true",
        "NO_COLOR": "1",
    }
    return Fixture(root, home, project, native, cli, peer, trace, ready,
                   write_profile(root / "offline.sb", root), env)


def seed_project(fixture, tool):
    commands = [
        ("/usr/bin/git", "init", "--quiet"),
        ("/usr/bin/git", "-c", "user.name=Synthetic", "-c", "user.email=fixture@example.invalid",
         "commit", "--quiet", "--allow-empty", "-m", "Synthetic setup fixture"),
    ]
    for command in commands:
        if fixture.run(*command)[0] != 0:
            raise ValueError("synthetic Git repository setup failed")
    relative, key, _ = TOOLS[tool]
    config = fixture.project / relative
    config.parent.mkdir(exist_ok=True)
    if tool == "codex":
        other = {"command": "/usr/bin/false", "enabled": False}
        config.write_text('[mcp_servers.unrelated_fixture]\ncommand = "/usr/bin/false"\nenabled = false\n',
                          encoding="utf-8")
        (fixture.home / "codex/config.toml").write_text(
            'cli_auth_credentials_store = "file"\n'
            f"[projects.{json.dumps(str(fixture.project))}]\n"
            'trust_level = "trusted"\n',
            encoding="utf-8",
        )
    else:
        other = {"command": "/usr/bin/false", "args": []}
        if tool == "opencode":
            other = {"type": "local", "command": ["/usr/bin/false"], "enabled": False}
        config.write_text(json.dumps({key: {"unrelated_fixture": other}}), encoding="utf-8")
    files = [config]
    if tool == "claude":
        local = fixture.home / "claude/.claude.json"
        local.write_text(json.dumps({"projects": {"/synthetic-other": {"mcpServers": {}}}}),
                         encoding="utf-8")
        files.append(local)
    return files, other


def setup_checks(fixture, tool):
    files, other = seed_project(fixture, tool)
    args = (fixture.cli, "setup", tool, "--project", fixture.project, "--json")
    status, output, _ = fixture.run(*args)
    result = {"first_exit": status}
    if status != 0:
        return result
    result["structured_report"] = isinstance(json.loads(output), dict)
    first = [path.read_bytes() for path in files]
    parse = tomllib.loads if tool == "codex" else json.loads
    _, config_key, actor_key = TOOLS[tool]
    entries = parse(first[0].decode())[config_key]
    entry = entries.get("hotsheet", {})
    result["other_entry_preserved"] = entries.get("unrelated_fixture") == other
    result["ai_actor"] = entry.get(actor_key, {}).get("HOTSHEET_ACTOR_ROLE") == "ai"
    if tool == "opencode":
        result["portable_command"] = entry.get("command") == ["hotsheet-mcp", "--project", "."]
    else:
        result["portable_command"] = entry.get("command") == "hotsheet-mcp" and entry.get("args") == [
            "--project", ".",
        ]
    if tool == "claude":
        projects = json.loads(first[1])["projects"]
        local = projects.get(str(fixture.project), {}).get("mcpServers", {}).get("hotsheet", {})
        result["absolute_local_override"] = (
            local.get("command") == str(fixture.peer)
            and local.get("args") == ["--project", str(fixture.project)]
            and local.get("env", {}).get("HOTSHEET_ACTOR_ROLE") == "ai"
        )
        result["other_checkout_preserved"] = projects.get("/synthetic-other") == {"mcpServers": {}}
    result["second_exit"] = fixture.run(*args)[0]
    result["byte_idempotent"] = first == [path.read_bytes() for path in files]
    return result


def peer_observations(fixture):
    rows = (
        [json.loads(line) for line in fixture.trace.read_text(encoding="utf-8").splitlines()]
        if fixture.trace.exists() else []
    )
    return {
        "expected_project_and_actor": bool(rows) and all(row["project"] and row["actor"] for row in rows),
        "methods": {method: sum(row["method"] == method for row in rows) for method in PEER_METHODS},
        "unexpected_request": any(row["method"] == "unexpected" for row in rows),
    }


def claude_status(fixture):
    code, stdout, stderr = fixture.run(fixture.native, "mcp", "get", "hotsheet")
    output = stdout + "\n" + stderr
    return {
        "exit": code,
        "local_scope": bool(re.search(r"^\s*scope:\s*local\b", output, re.I | re.M)),
        "connected": bool(re.search(r"^\s*status:\s*[^\w\r\n]*connected\b", output, re.I | re.M)),
    }


def codex_status(fixture):
    result = {}
    schema = fixture.root / "schema"
    schema.mkdir()
    code, _, _ = fixture.run(fixture.native, "app-server", "generate-json-schema", "--out", schema)
    result["schema_exit"] = code
    shapes = (("ThreadStartParams", {"cwd", "ephemeral", "sandbox", "approvalPolicy"}),
              ("ListMcpServerStatusParams", {"threadId", "serverName"}))
    for name, fields in shapes:
        path = next(schema.rglob(f"{name}.json"), None)
        if not path or not fields.issubset(json.loads(path.read_text(encoding="utf-8")).get("properties", {})):
            result["accepted_protocol"] = False
            return result
    result["accepted_protocol"] = True
    command = [*fixture.sandbox, str(fixture.native), "app-server", "--listen", "stdio://"]
    with owned_process(command, cwd=fixture.project, env=fixture.env, stdin=subprocess.PIPE,
                       stderr=subprocess.DEVNULL) as child:
        buffer = b""

        def send(method, params=None, request_id=None):
            message = {"method": method}
            if params is not None:
                message["params"] = params
            if request_id is not None:
                message["id"] = request_id
            child.stdin.write(json.dumps(message).encode() + b"\n")
            child.stdin.flush()

        def request(request_id, method, params):
            nonlocal buffer
            started = time.monotonic()
            send(method, params, request_id)
            deadline = started + COMMAND_TIMEOUT
            while time.monotonic() < deadline:
                while b"\n" in buffer:
                    line, buffer = buffer.split(b"\n", 1)
                    row = json.loads(line)
                    if row.get("id") == request_id:
                        result[method + "_ms"] = round((time.monotonic() - started) * 1000)
                        if "error" in row:
                            result[method + "_error"] = row["error"].get("code")
                        return row.get("result")
                ready, _, _ = select.select([child.stdout], [], [], max(0, deadline - time.monotonic()))
                if not ready:
                    break
                chunk = os.read(child.stdout.fileno(), 65536)
                if not chunk or len(buffer) + len(chunk) > 1048576:
                    break
                buffer += chunk
            result[method + "_no_response"] = True
            return None

        initialized = request(1, "initialize", {
            "clientInfo": {"name": "hotsheet-synthetic", "version": "0.0.0"},
            "capabilities": {"experimentalApi": True},
        })
        if isinstance(initialized, dict):
            send("initialized")
            response = request(2, "thread/start", {
                "cwd": str(fixture.project), "ephemeral": True,
                "sandbox": "read-only", "approvalPolicy": "never",
            })
            thread = response.get("thread") if isinstance(response, dict) else None
            thread = thread if isinstance(thread, dict) else {}
            result["exact_project"] = thread.get("cwd") == str(fixture.project)
            if result["exact_project"] and isinstance(thread.get("id"), str):
                response = request(3, "mcpServerStatus/list", {"threadId": thread["id"], "serverName": "hotsheet"})
                records = response.get("data", []) if isinstance(response, dict) else []
                if isinstance(records, list):
                    entry = next((
                        row for row in records if isinstance(row, dict) and row.get("name") == "hotsheet"
                    ), {})
                    tools = entry.get("tools")
                    result["synthetic_tool_seen"] = isinstance(tools, dict) and "synthetic_status" in tools
        child.stdin.close()
        result["exit"] = child.wait(timeout=3)
    return result


PORT_GUARD_SOURCE = """
import socket
import sys
with socket.socket() as selected:
    selected.bind(("127.0.0.1", int(sys.argv[1])))
with socket.socket() as unrelated:
    try:
        unrelated.bind(("127.0.0.1", 0))
    except PermissionError:
        raise SystemExit(0)
raise SystemExit(1)
"""


def opencode_status(fixture):
    result = {}
    with socket.socket() as reserve:
        reserve.bind(("127.0.0.1", 0))
        port = reserve.getsockname()[1]
    sandbox = write_profile(fixture.root / "loopback.sb", fixture.root, port=port)
    result["exact_port_guard"] = command_output(
        [*sandbox, sys.executable, "-c", PORT_GUARD_SOURCE, str(port)],
        cwd=fixture.project, env=fixture.env,
    )[0] == 0
    if not result["exact_port_guard"]:
        return result
    binding = f"127.0.0.1:{port}"

    def listeners():
        status = subprocess.run(
            ["/usr/sbin/lsof", "-nP", f"-iTCP@{binding}", "-sTCP:LISTEN", "-Fp"],
            capture_output=True, text=True, timeout=3,
        )
        return {int(row[1:]) for row in status.stdout.splitlines() if row.startswith("p")}

    if listeners():
        return {**result, "listener_already_present": True}
    password = secrets.token_urlsafe(32)
    credentials = base64.b64encode(f"opencode:{password}".encode()).decode()
    query = urlencode({"location[directory]": str(fixture.project)})

    def read(route):
        connection = HTTPConnection("127.0.0.1", port, timeout=10)
        try:
            connection.request("GET", f"{route}?{query}", headers={"Authorization": f"Basic {credentials}"})
            response = connection.getresponse()
            return response.status, json.load(response) if response.status == 200 else None
        finally:
            connection.close()

    command = [*sandbox, str(fixture.native), "serve", "--hostname", "127.0.0.1", "--port", str(port)]
    env = {
        **fixture.env,
        "OPENCODE_PASSWORD": password,
        "OPENCODE_DISABLE_AUTOUPDATE": "true",
        "OPENCODE_DISABLE_MODELS_FETCH": "true",
    }
    os.mkfifo(fixture.ready, 0o600)
    ready_fd = os.open(fixture.ready, os.O_RDWR | os.O_NONBLOCK)
    try:
        with owned_process(command, cwd=fixture.project, env=env,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL) as child:
            result["owns_listener"] = False
            deadline = time.monotonic() + 12
            while child.poll() is None and time.monotonic() < deadline:
                observed = listeners()
                if observed:
                    result["owns_listener"] = observed == {child.pid}
                    break
                time.sleep(0.1)
            if result["owns_listener"]:
                result["stage"] = "config"
                code, sources = read("/api/config")
                result["config_http"] = code
                path = str(fixture.project / TOOLS["opencode"][0])
                result["exact_config"] = isinstance(sources, list) and any(
                    isinstance(row, dict) and row.get("path") == path for row in sources
                )
                result["stage"] = "mcp"
                code, envelope = read("/api/mcp")
                # The first status read can precede connection. Recheck once on the
                # readiness event from the synthetic peer.
                available, _, _ = select.select([ready_fd], [], [], 6)
                result["peer_ready"] = bool(available and os.read(ready_fd, 128))
                if result["peer_ready"]:
                    code, envelope = read("/api/mcp")
                result["mcp_http"] = code
                location = envelope.get("location", {}) if isinstance(envelope, dict) else {}
                records = envelope.get("data", []) if isinstance(envelope, dict) else []
                result["exact_project"] = (
                    isinstance(location, dict) and location.get("directory") == str(fixture.project)
                )
                if isinstance(records, list):
                    row = next((
                        item for item in records if isinstance(item, dict) and item.get("name") == "hotsheet"
                    ), {})
                    state = row.get("status")
                    result["connected"] = isinstance(state, dict) and state.get("status") == "connected"
                result.pop("stage")
    except (OSError, ValueError) as error:
        result["request_error"] = type(error).__name__
    finally:
        os.close(ready_fd)
    result["listener_reaped"] = not listeners()
    return result


def antigravity_status(fixture):
    code, out, err = fixture.run(fixture.native, "--help")
    flags = ("--print", "--model", "--effort", "--conversation", "--prompt-interactive", "--output-format")
    return {
        "help_exit": code,
        "documented_flags": {flag: flag in out + err for flag in flags},
        "workspace_discovery": "unverified",
        "follow_up": "HS2-S34DSE",
    }


def verify(fixture, tool):
    status, stdout, stderr = fixture.run(fixture.native, "--version")
    version = re.search(r"(?<![0-9.])[0-9]+\.[0-9]+\.[0-9]+(?![0-9.])", stdout + stderr)
    report = {"tool": tool, "version_exit": status, "version": version.group() if version else None}
    setup = setup_checks(fixture, tool)
    report["setup"] = setup
    if status != 0 or version is None or setup.get("first_exit") != 0 or setup.get("second_exit") != 0:
        return report, 1
    if any(value is False for value in setup.values()):
        return report, 1
    probes = {"claude": claude_status, "codex": codex_status, "opencode": opencode_status,
              "antigravity": antigravity_status}
    native = probes[tool](fixture)
    report["native"] = native
    if tool == "antigravity":
        help_verified = native["help_exit"] == 0 and all(native["documented_flags"].values())
        return report, 3 if help_verified else 1
    report["peer"] = peer = peer_observations(fixture)
    if tool == "codex":
        native_ok = native.get("synthetic_tool_seen") is True and native.get("exit") == 0
        report["file_auth_empty"] = not (fixture.home / "codex/auth.json").exists()
        native_ok = native_ok and report["file_auth_empty"]
    elif tool == "claude":
        native_ok = native["exit"] == 0 and native["connected"] and native["local_scope"]
    else:
        native_ok = all(native.get(key) is True for key in (
            "exact_port_guard", "owns_listener", "exact_config", "peer_ready", "exact_project", "connected",
            "listener_reaped",
        ))
    handshake = peer["expected_project_and_actor"] and not peer["unexpected_request"] and all(
        peer["methods"].values()
    )
    report["native_mcp_verified"] = native_ok and handshake
    return report, 0 if report["native_mcp_verified"] else 1


def executable(value):
    path = Path(value).expanduser().resolve()
    if not path.is_file() or not os.access(path, os.X_OK):
        raise argparse.ArgumentTypeError("expected the path to an installed executable")
    return path


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--tool", choices=TOOLS, required=True)
    parser.add_argument("--hotsheet-cli", type=executable, required=True)
    parser.add_argument("--native", type=executable, required=True)
    args = parser.parse_args()
    if sys.version_info < (3, 11):
        parser.error("the installed-tool check requires Python 3.11 or later")
    if sys.platform != "darwin" or not Path("/usr/bin/sandbox-exec").is_file():
        parser.error("the installed-tool check requires macOS sandbox-exec")
    if Path(sys.executable).resolve().is_relative_to(Path.home().resolve()):
        parser.error("use a Python 3.11+ executable outside the private home denied to the synthetic peer")
    try:
        with tempfile.TemporaryDirectory(prefix="hs2-native-mcp-", dir="/private/tmp") as temp:
            fixture = create_fixture(Path(temp).resolve(), args)
            report, status = verify(fixture, args.tool)
    except (OSError, SyntaxError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        report = {"tool": args.tool, "probe_error": type(error).__name__}
        status = 1
    print(json.dumps(report, sort_keys=True))
    return status


if __name__ == "__main__":
    raise SystemExit(main())
