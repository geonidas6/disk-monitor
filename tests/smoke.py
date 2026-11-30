"""HTTP integration against an isolated monitor on 127.0.0.1:18080.

Creates/deletes only Docker resources named disk-monitor-smoke-<random>.
Run: python3 tests/smoke.py (after starting the test container, see operations).
"""
import json
import os
import subprocess
import urllib.request
import urllib.error
import uuid

BASE = os.environ.get("TEST_URL", "http://127.0.0.1:18080")
TOKEN = ""


def api(path, data=None, status=200, token=True, headers=None):
    hdr = {"Content-Type": "application/json"}
    if token:
        hdr["Authorization"] = "Bearer " + TOKEN
    hdr.update(headers or {})
    req = urllib.request.Request(BASE + path, headers=hdr,
        data=None if data is None else json.dumps(data).encode())
    try:
        response = urllib.request.urlopen(req, timeout=300)
    except urllib.error.HTTPError as exc:
        response = exc
    result = json.loads(response.read())
    assert response.code == status, (path, response.code, result)
    return result


def docker(*args):
    return subprocess.check_output(["docker", *args], text=True).strip()


def execute(plan, **kwargs):
    return api("/disks/cleanup/execute", {
        "plan_id": plan["id"], "confirmation": plan["confirmation"]}, **kwargs)


if __name__ == "__main__":
    assert api("/health", token=False)["runtime"] == "rust"
    api("/disks/stats", status=401, token=False)
    api("/auth/login", {"email": "test@example.com", "password": "incorrect"}, status=401, token=False)
    TOKEN = api("/auth/login", {"email": "test@example.com", "password": "smoke-password-long"}, token=False)["token"]
    assert api("/disks/stats")["total"] > 0
    api("/disks/cleanup/preview", {"action": "nvm"}, status=400)
    api("/disks/cleanup/preview", {"action": "docker_volumes", "targets": ["-f"]}, status=400)
    api("/disks/cleanup/preview", {"action": "docker_volumes"}, status=400)
    api("/disks/cleanup/execute/cron", {"action": "safe"}, token=False, status=401)
    api("/disks/cleanup/execute/cron", {"action": "docker_volumes"}, token=False,
        headers={"X-Internal-Token": "s" * 64}, status=400)
    api("/admin/policy", {"enabled": False, "threshold": 1, "interval_minutes": 1}, status=400)
    assert not api("/admin/policy")["enabled"]
    suffix = uuid.uuid4().hex[:12]
    volume = "disk-monitor-smoke-" + suffix
    name = volume + "-container"
    cid = ""
    try:
        docker("volume", "create", volume)
        cid = docker("create", "--name", name, "--mount", "source=" + volume + ",target=/test",
            "--entrypoint", "/bin/sh", "nginx:alpine", "-c", "sleep 300")
        api("/disks/cleanup/preview", {"action": "docker_volumes", "targets": [volume]}, status=400)
        plan = api("/disks/cleanup/preview", {"action": "docker_containers", "targets": [cid]})
        docker("start", cid)
        assert not execute(plan)["ok"], "A running container must never be deleted"
        docker("stop", "-t", "1", cid)
        plan = api("/disks/cleanup/preview", {"action": "docker_containers", "targets": [cid]})
        assert execute(plan)["ok"]
        assert subprocess.run(["docker", "inspect", cid], stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL).returncode != 0, "Container still exists after cleanup"
        execute(plan, status=400)
        assert docker("volume", "inspect", "--format", "{{.Name}}", volume) == volume
        plan = api("/disks/cleanup/preview", {"action": "docker_volumes", "targets": [volume]})
        api("/disks/cleanup/execute", {"plan_id": plan["id"], "confirmation": "wrong"}, status=400)
        assert execute(plan)["ok"]
        assert subprocess.run(["docker", "volume", "inspect", volume], stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL).returncode != 0, "Volume still exists after cleanup"
        # Put deliberately old files in the isolated tmpfs cache mounts and
        # verify the API removes the files, not merely that it returns success.
        for cache in ("npm", "pip"):
            fixture = "/cleanup/{}/disk-monitor-smoke-{}".format(cache, suffix)
            subprocess.run(["docker", "exec", "disk-monitor-rust-test", "sh", "-c",
                "printf fixture > \"$1\" && touch -a -m -d '10 days ago' \"$1\"", "sh", fixture], check=True)
            plan = api("/disks/cleanup/preview", {"action": cache})
            result = execute(plan)
            assert result["ok"], result
            subprocess.run(["docker", "exec", "disk-monitor-rust-test", "test", "!", "-e", fixture], check=True)
        # Match the ownership/mode of a host journal directory. The dedicated
        # capability lets journalctl delete archived entries there.
        subprocess.run(["docker", "exec", "disk-monitor-rust-test", "chmod", "2755", "/cleanup/journal"], check=True)
        plan = api("/disks/cleanup/preview", {"action": "logs"})
        result = execute(plan)
        assert result["ok"], result
        history = api("/disks/history")
        assert any(row["status"] == "partial" for row in history)
        assert any(row["action"] == "npm" and row["status"] == "ok" for row in history)
        assert any(row["action"] == "logs" and row["status"] == "ok" for row in history)
        print("PASS: authentication, policies, active-resource protection, confirmations, single-use plans, Docker deletions, cache cleanup, audit")
    finally:
        subprocess.run(["docker", "rm", "-f", name], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        subprocess.run(["docker", "volume", "rm", volume], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
