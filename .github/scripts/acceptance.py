"""Live acceptance: set up real runners with the ghrunner CLI and prove them with real jobs.

Runs on a disposable host. Every change goes through the CLI under test, with a
GitHub App account it saves itself; GitHub's view is checked independently with
the installation token in GH_TOKEN. Jobs run in a test repository whose probe
workflow fails when the runner account can reach anything it must not.
Secrets never reach the transcript: it is filtered before anything is written.
"""

import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import re
import shlex
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.error
import urllib.request

SECRET = re.compile(
    r"gh[opsu]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|\b[A-Z0-9]{29}\b"
    r"|-----BEGIN [A-Z ]*PRIVATE KEY-----.*?-----END [A-Z ]*PRIVATE KEY-----",
    re.S,
)
NODE = "24.23.0"
PINNED, OLDER = "2.338.2", "2.338.0"


def redact(text):
    return SECRET.sub("[redacted]", text)


class Failed(Exception):
    pass


class Terminal:
    """ghrunner manager in a real pseudo-terminal, answered as a person would type."""

    PROMPT = "Number, /search, b back, q quit: "
    TROUBLE = ("Failed: ", "Stopped partway", "Nothing was changed: ", "Stopped. ")

    def __init__(self, driver, *argv, cols=60):
        import fcntl, pty, struct, termios  # POSIX only; the manager suite runs on Linux
        self.d = driver
        self.pid, self.fd = pty.fork()
        if self.pid == 0:  # the child: its own session with the terminal as controlling tty, so Ctrl-C works
            try:
                os.execv(argv[0], list(argv))
            finally:
                os._exit(127)
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", 30, cols, 0, 0))  # a narrow terminal
        self.screen, self.seen, self.code = "", 0, None
        driver.note("$ " + shlex.join(["ghrunner", *argv[1:]]) + "  (in a pseudo-terminal)")

    def read(self, wait):
        import select
        ready, _, _ = select.select([self.fd], [], [], wait)
        if not ready:
            return True
        try:
            chunk = os.read(self.fd, 65536)
        except OSError:  # Linux reports the closed terminal as EIO
            chunk = b""
        if not chunk:
            return False
        text = chunk.decode(errors="replace").replace("\r\n", "\n")
        self.screen += text
        self.d.log.write(redact(text))
        self.d.log.flush()
        return True

    def expect(self, *texts, timeout=180, trouble=True):
        """Wait until one of texts appears after what was already matched; return the screen up to it."""
        deadline = time.monotonic() + timeout
        while True:
            new = self.screen[self.seen:]
            if trouble and any(t in new for t in self.TROUBLE):
                raise Failed("the manager reported a problem: " + redact(new[-800:]))
            hits = [(new.index(t), t) for t in texts if t in new]
            if hits:
                at, text = min(hits)
                self.seen += at + len(text)
                return new[:at + len(text)]
            left = deadline - time.monotonic()
            if left <= 0 or not self.read(min(left, 5)):
                raise Failed(f"the manager did not show {texts!r}; last screen: {redact(new[-800:])!r}")

    def type(self, text):
        os.write(self.fd, text.encode() + b"\r")

    def answer(self, question, text, **kw):
        self.expect(question, **kw)
        self.type(text)

    def pick(self, label, timeout=180):
        """Choose the menu entry with exactly this label by its number, as shown on screen."""
        menu = self.expect(self.PROMPT, timeout=timeout)
        cut = menu.rfind("\n== ")  # this menu only; the header may already be matched by an earlier expect
        menu = menu[cut:] if cut >= 0 else menu
        found = re.search(r"^\s*(\d+)  " + re.escape(label) + r"( — .*| \(unavailable\))?$", menu, re.M)
        if not found:
            raise Failed(f"no {label!r} in the menu:\n{menu}")
        self.type(found.group(1))

    def close(self, timeout=60):
        deadline = time.monotonic() + timeout
        while self.code is None and time.monotonic() < deadline:
            pid, status = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                self.code = os.waitstatus_to_exitcode(status)
            else:
                self.read(1)
        if self.code is None:
            os.kill(self.pid, 9)
            os.waitpid(self.pid, 0)
            raise Failed("the manager did not exit")
        while self.read(0):
            pass
        os.close(self.fd)
        self.d.note(f"(manager exit {self.code})")
        return self.code


class Driver:
    def __init__(self, args):
        self.cli = str(Path(args.cli).resolve())
        self.repo = args.repo
        self.org = args.repo.split("/")[0]
        self.prefix = args.prefix
        self.log = open(Path(args.evidence) / "transcript.txt", "a", encoding="utf-8")
        self.results = []
        self.account = ""
        self.created = []
        self.evidence = Path(args.evidence)
        self.desktop = args.desktop
        self.facts = {}

    def note(self, text):
        text = redact(text)
        print(text, flush=True)
        self.log.write(text + "\n")
        self.log.flush()

    def run(self, *args, elevated=False, check=True, timeout=1500, secret_input=None):
        """Run the CLI. Elevated commands get a terminal, so the CLI asks sudo as a person would.
        secret_input is typed at the terminal's prompts (a backup passphrase); it is never logged."""
        cmd = [self.cli, *args]
        if self.account and args[0] in {"runner", "workflow", "toolchain", "fleet"}:
            cmd += ["--account", self.account]
        shown = cmd
        if elevated and sys.platform == "darwin":
            cmd = ["script", "-q", "/dev/null", *cmd]
        elif elevated and sys.platform.startswith("linux"):
            cmd = ["script", "-qec", shlex.join(cmd), "/dev/null"]
        self.note("$ " + shlex.join(["ghrunner", *shown[1:]]))
        try:
            done = subprocess.run(cmd, input=secret_input, stdin=None if secret_input else subprocess.DEVNULL,
                                  capture_output=True, text=True, timeout=timeout)
        except subprocess.TimeoutExpired as err:
            raise Failed(f"timed out: {' '.join(args)}") from err
        out = (done.stdout + done.stderr).replace("\r\n", "\n")
        if secret_input:
            for line in secret_input.splitlines():
                out = out.replace(line, "[typed]")
        self.note(out.rstrip() + f"\n(exit {done.returncode})")
        self.last = out
        if check and done.returncode != 0:
            raise Failed(f"exit {done.returncode}: {' '.join(args)}")
        return done.returncode, done.stdout.replace("\r\n", "\n")

    def json(self, *args):
        _, out = self.run(*args)
        return json.loads(out[out.index(next(c for c in out if c in "[{")):])

    def api(self, path, method="GET", body=None):
        request = urllib.request.Request(
            "https://api.github.com/" + path, method=method, data=None if body is None else json.dumps(body).encode(),
            headers={"Authorization": "Bearer " + os.environ["GH_TOKEN"], "Content-Type": "application/json",
                     "Accept": "application/vnd.github+json", "X-GitHub-Api-Version": "2022-11-28"})
        with urllib.request.urlopen(request, timeout=60) as response:
            body = response.read()
            return json.loads(body) if body else None

    def step(self, name, fn, *args):
        self.note(f"\n=== {name}")
        start = time.monotonic()
        try:
            fn(*args)
        except Exception as err:  # every step reports, then the run fails as a whole
            if not isinstance(err, Failed):  # an unexpected error: where it came from
                self.note(redact(traceback.format_exc()))
            self.results.append((name, "FAIL", redact(str(err))))
            self.note(f"--- FAIL {name}: {redact(str(err))}")
            return False
        self.results.append((name, "PASS", f"{time.monotonic() - start:.0f}s"))
        self.note(f"--- PASS {name}")
        return True

    # GitHub's view, independent of the CLI

    def github_runners(self):
        repo = self.api(f"repos/{self.repo}/actions/runners?per_page=100")["runners"]
        org = self.api(f"orgs/{self.org}/actions/runners?per_page=100")["runners"]
        return {r["name"]: r for r in repo + org}

    def wait_online(self, name, busy=None, timeout=300):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            runner = self.github_runners().get(name)
            if runner and runner["status"] == "online" and (busy is None or runner["busy"] == busy):
                return runner
            time.sleep(5)
        raise Failed(f"{name} was not online{'' if busy is None else ' and busy' if busy else ' and idle'} on GitHub")

    def local(self, name):
        for status in self.json("runner", "list"):
            if status["record"]["request"]["name"] == name:
                return status
        raise Failed(f"{name} is not in runner list")

    # Jobs

    def dispatch(self, label, **inputs):
        tag = hashlib.sha256(f"{label}{time.time()}".encode()).hexdigest()[:8]
        if not self.account:  # a runner added with a registration token, before any account is saved
            return self.dispatch_api(label, tag, inputs)
        args = ["workflow", "dispatch", self.repo, "probe.yml", "--input", f"label={label}", "--input", f"tag={tag}"]
        for key, value in inputs.items():
            args += ["--input", f"{key}={value}"]
        for attempt in range(3):
            code, out = self.run(*args, check=False)
            # GitHub sometimes answers 5xx; the unique tag keeps a retry from being confused with another run.
            if code == 0 or "GitHub API HTTP 5" not in self.last or attempt == 2:
                break
            time.sleep(15)
        if code != 0:
            raise Failed(f"exit {code}: {' '.join(args)}")
        run_id = json.loads(out[out.index("{"):]).get("run_id")
        if run_id:
            return run_id
        title = f"probe {label} {tag}"
        deadline = time.monotonic() + 120
        while time.monotonic() < deadline:
            for run in self.json("workflow", "runs", self.repo, "--limit", "30"):
                if run.get("display_title") == title:
                    return run["id"]
            time.sleep(4)
        raise Failed(f"the dispatched run '{title}' did not appear")

    def dispatch_api(self, label, tag, inputs):
        """GitHub's REST API with the independent token, for when the CLI has no account to dispatch with."""
        title = f"probe {label} {tag}"
        self.note(f"# dispatch probe.yml ({title}) through GitHub's API: {inputs}")
        branch = self.api(f"repos/{self.repo}")["default_branch"]
        self.api(f"repos/{self.repo}/actions/workflows/probe.yml/dispatches", "POST",
                 {"ref": branch, "inputs": {"label": label, "tag": tag, **inputs}})
        deadline = time.monotonic() + 120
        while time.monotonic() < deadline:
            for run in self.api(f"repos/{self.repo}/actions/runs?event=workflow_dispatch&per_page=30")["workflow_runs"]:
                if run.get("display_title") == title:
                    return run["id"]
            time.sleep(4)
        raise Failed(f"the dispatched run '{title}' did not appear")

    def finish(self, run_id, timeout=900):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            try:
                run = self.api(f"repos/{self.repo}/actions/runs/{run_id}")
            except urllib.error.HTTPError as err:
                if err.code != 404 and err.code < 500:  # a new run can be unreadable for a moment
                    raise
                time.sleep(6)
                continue
            if run["status"] == "completed":
                self.note(f"run {run['html_url']} conclusion={run['conclusion']}")
                return run["conclusion"]
            time.sleep(6)
        self.api(f"repos/{self.repo}/actions/runs/{run_id}/cancel", "POST")
        raise Failed(f"run {run_id} did not finish")

    def job(self, label, **inputs):
        conclusion = self.finish(self.dispatch(label, **inputs))
        if conclusion != "success":
            raise Failed(f"the probe job on {label} ended {conclusion}")

    # Scenario

    def add_account(self):
        key = os.environ.pop("ACCEPTANCE_APP_KEY")
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "app.pem"
            fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
            with os.fdopen(fd, "w") as handle:
                handle.write(key)
            del key
            profile = self.json("account", "add-app", "--app-id", os.environ["ACCEPTANCE_APP_ID"],
                                "--installation", os.environ["ACCEPTANCE_INSTALLATION_ID"], "--key-file", str(path))
        self.account = profile["id"]
        self.json("account", "verify", "--account", self.account)

    def add(self, name, url, *extra):
        self.created.append(name)
        self.run("runner", "add", "--url", url, "--name", name, "--labels", name, "--yes", *extra, elevated=True)

    def repo_runner(self):
        name = self.prefix + "r"
        self.run("preflight", "--url", f"https://github.com/{self.repo}")
        self.add(name, f"https://github.com/{self.repo}")
        status = self.local(name)
        if not status["service"]["running"] or not status["service"]["start_at_boot"]:
            raise Failed(f"service state after setup: {status['service']}")
        self.wait_online(name)
        self.job(name, expect_user=status["record"]["request"]["user"])

    def busy_guard(self):
        name = self.prefix + "r"
        run_id = self.dispatch(name, sleep="90")
        self.wait_online(name, busy=True, timeout=240)
        code, _ = self.run("runner", "stop", name, elevated=True, check=False)
        if code == 0:
            raise Failed("stop went ahead while a job was running")
        if not self.local(name)["service"]["running"]:
            raise Failed("the refused stop stopped the service")
        if self.finish(run_id) != "success":
            raise Failed("the busy job did not finish successfully")

    def lifecycle(self):
        name = self.prefix + "r"
        for action, running, boot in (("stop", False, True), ("start", True, True), ("restart", True, True),
                                      ("disable", True, False), ("enable", True, True)):
            self.run("runner", action, name, elevated=True)
            service = self.local(name)["service"]
            if service["running"] != running or service["start_at_boot"] != boot:
                raise Failed(f"after {action}: {service}")
        self.wait_online(name)
        self.job(name)

    def toolchain(self):
        name = self.prefix + "r"
        self.run("toolchain", "install", "node", NODE, "--runner", name, elevated=True)
        self.job(name, node=NODE)

    def org_runner(self):
        name = self.prefix + "o"
        self.add(name, f"https://github.com/{self.org}")
        status = self.local(name)
        self.wait_online(name)
        self.job(name, expect_user=status["record"]["request"]["user"])
        self.remove(name)

    def jit(self):
        name = self.prefix + "j"
        self.add(name, f"https://github.com/{self.repo}", "--jit")
        cmd = [self.cli, "runner", "jit", name, "--jobs", "1", "--account", self.account]
        if sys.platform == "darwin":
            cmd = ["script", "-q", "/dev/null", *cmd]
        elif sys.platform.startswith("linux"):
            cmd = ["script", "-qec", shlex.join(cmd), "/dev/null"]
        self.note("$ ghrunner runner jit " + name + " --jobs 1")
        supervisor = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        try:
            self.job(name)
            supervisor.wait(timeout=300)
        finally:  # the supervisor's output explains a job that never ran, too
            if supervisor.poll() is None:
                supervisor.kill()
            out, _ = supervisor.communicate()
            self.note(out.replace("\r\n", "\n").rstrip() + f"\n(exit {supervisor.returncode})")
        if supervisor.returncode != 0:
            raise Failed("the JIT supervisor did not finish cleanly after one job")
        if name in self.github_runners():
            raise Failed("the single-use JIT registration is still on GitHub")
        self.remove(name)

    def remove(self, name):
        self.run("runner", "remove", name, "--unregister", "--delete-workspace", "--delete-user", "--yes", elevated=True)
        self.created.remove(name)
        if any(s["record"]["request"]["name"] == name for s in self.json("runner", "list")):
            raise Failed(f"{name} is still listed after removal")
        if name in self.github_runners():
            raise Failed(f"{name} is still registered on GitHub after removal")

    def remove_repo_runner(self):
        self.remove(self.prefix + "r")

    def popen(self, *args):
        cmd = [self.cli, *args, "--account", self.account]
        if sys.platform == "darwin":
            cmd = ["script", "-q", "/dev/null", *cmd]
        elif sys.platform.startswith("linux"):
            cmd = ["script", "-qec", shlex.join(cmd), "/dev/null"]
        self.note("$ " + shlex.join(["ghrunner", *args]))
        return subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)

    def sudo(self, *cmd):
        """Test fixtures and damage only; never part of what the product does."""
        self.note("# fixture: sudo " + shlex.join(cmd))
        done = subprocess.run(["sudo", "-n", *cmd], capture_output=True, text=True, timeout=120)
        if done.returncode != 0:
            raise Failed(f"fixture failed: {shlex.join(cmd)}: {done.stderr.strip()}")
        return done.stdout

    def github_version(self, name, want):
        deadline = time.monotonic() + 300
        while time.monotonic() < deadline:
            runner = self.github_runners().get(name)
            if runner and runner["status"] == "online" and runner.get("version") == want:
                return
            time.sleep(5)
        raise Failed(f"GitHub did not report {name} online at version {want}")

    # Recovery and upgrades (Linux)

    def upgrades(self):
        name = self.prefix + "u"
        self.add(name, f"https://github.com/{self.repo}", "--disable-update")
        self.wait_online(name)
        deadline = time.monotonic() + 4500  # room for one wait on GitHub's hourly release lookup limit
        for action, version in ((("update", name, "--version", OLDER), OLDER), (("rollback", name), PINNED)):
            while (code := self.run("runner", *action, elevated=True, check=False)[0]) != 0:
                if not self.rate_limited(deadline, self.last):
                    raise Failed(f"exit {code}: runner {' '.join(action)}")
            record = self.local(name)["record"]
            if record["runner_version"] != version:
                raise Failed(f"after {action[0]} the record says {record['runner_version']}, not {version}")
            self.github_version(name, version)
            self.job(name)

    def delete_service(self, name):
        """Damage for repair: the service goes away the way a person or a cleanup tool would remove it."""
        service = f"io.github.soykot360.runner.{name}"
        if sys.platform == "win32":
            for cmd in (["sc.exe", "stop", service], ["sc.exe", "delete", service]):
                self.note("# fixture: " + " ".join(cmd))
                self.note(subprocess.run(cmd, capture_output=True, text=True).stdout.strip())
            for _ in range(30):  # SCM deletes it once nothing holds a handle
                if subprocess.run(["sc.exe", "query", service], capture_output=True).returncode != 0:
                    return
                time.sleep(2)
            raise Failed(f"fixture: the service {service} did not go away")
        if sys.platform == "darwin":
            self.sudo("launchctl", "bootout", f"system/{service}")
            self.sudo("rm", "-f", f"/Library/LaunchDaemons/{service}.plist", f"/opt/github-runner-manager/services/{service}.plist")
            return
        self.sudo("systemctl", "disable", "--now", f"{service}.service")
        self.sudo("rm", "-f", f"/etc/systemd/system/{service}.service")
        self.sudo("systemctl", "daemon-reload")

    def repair(self):
        name = self.prefix + "u"
        self.delete_service(name)
        if self.local(name)["service"]["installed"]:
            raise Failed("the damage did not take")
        self.run("runner", "repair", name, elevated=True)
        service = self.local(name)["service"]
        if not (service["installed"] and service["running"] and service["start_at_boot"]):
            raise Failed(f"after repair: {service}")
        self.wait_online(name)
        self.job(name)
        self.remove(name)

    def resume(self):
        name = self.prefix + "i"
        args = ("runner", "add", "--url", f"https://github.com/{self.repo}", "--name", name, "--labels", name, "--yes")
        self.created.append(name)
        first = self.popen(*args)
        seen = []
        for line in first.stdout:
            seen.append(line.rstrip())
            if line.startswith("[done] package"):
                first.terminate()  # like closing the terminal mid-setup
                break
        first.wait(timeout=60)
        self.note("\n".join(seen) + f"\n(interrupted, exit {first.returncode})")
        if not any(l.startswith("[done] package") for l in seen):
            raise Failed("setup did not reach the package step")
        status = self.local(name)
        if not status.get("problem"):
            raise Failed("an interrupted setup was reported complete")
        self.run(*args, elevated=True)
        if "[done] register" not in self.last or "[done] verify" not in self.last:
            raise Failed("the second run did not finish the remaining steps")
        self.wait_online(name)
        self.job(name, expect_user=status["record"]["request"]["user"])
        self.remove(name)

    def adopt(self):
        name = self.prefix + "a"
        folder = Path(tempfile.mkdtemp(prefix="hand-made-runner-"))
        (folder / "runner").mkdir(mode=0o700)
        _, out = self.run("runner", "package", "stage", str(folder / "runner"))
        runner = Path(json.loads(out[out.index("{"):])["path"])
        token = self.api(f"repos/{self.repo}/actions/runners/registration-token", "POST")["token"]
        self.note(f"# by hand: ./config.sh --unattended --url https://github.com/{self.repo} --name {name} --labels {name} --token [redacted]")
        config = [str(runner / "config.cmd")] if sys.platform == "win32" else ["./config.sh"]
        done = subprocess.run([*config, "--unattended", "--url", f"https://github.com/{self.repo}", "--name", name,
                               "--labels", name, "--disableupdate", "--token", token],
                              cwd=runner, capture_output=True, text=True, timeout=300)
        del token
        self.note(redact(done.stdout + done.stderr).rstrip())
        if done.returncode != 0:
            raise Failed("config.sh failed")
        self.created.append(name)
        self.run("runner", "adopt", str(runner), "--yes", elevated=True)
        status = self.local(name)
        if status["record"]["request"].get("adopt_from") != str(runner):
            raise Failed("the record does not show the adopted folder")
        self.wait_online(name)
        self.job(name, expect_user=status["record"]["request"]["user"])
        self.remove(name)

    # Privilege and permissions (Linux)

    def privileges(self):
        name = self.prefix + "p"
        ro, rw, secret = "/srv/ghrm-ro", "/srv/ghrm-rw", "/srv/ghrm-secret"
        for folder in (ro, rw, secret):
            self.sudo("install", "-d", "-m", "700", folder)
            self.sudo("sh", "-c", f"echo data > {folder}/file")
        self.sudo("setfacl", "-m", "u:nobody:r-x", rw)  # a prior entry that must survive
        before = self.sudo("getfacl", "-p", ro, rw, secret)
        self.add(name, f"https://github.com/{self.repo}", "--read", ro, "--write", rw, "--docker", "--outbound", "web")
        status = self.local(name)
        self.wait_online(name)
        self.job(name, expect_user=status["record"]["request"]["user"], read=ro, write=rw, denied=secret,
                 docker="true", outbound="true")
        self.remove(name)
        after = self.sudo("getfacl", "-p", ro, rw, secret)
        if after != before:
            raise Failed("folder permissions differ after removal:\n" + before + "\n---\n" + after)
        tables = self.sudo("nft", "list", "tables") if Path("/usr/sbin/nft").exists() else ""
        if "github" in tables or "runner" in tables:
            raise Failed("the outbound rules outlived the runner: " + tables)

    # Shared restricted user (Linux)

    def shared(self):
        """Two runners share one restricted user and folder; removing one keeps everything the other needs."""
        first, second = self.prefix + "s", self.prefix + "t"
        repo = f"https://github.com/{self.repo}"
        folder, secret = "/srv/ghrm-shared", "/srv/ghrm-private"
        for f in (folder, secret):
            self.sudo("install", "-d", "-m", "700", f)
            self.sudo("sh", "-c", f"echo data > {f}/file")
        self.sudo("setfacl", "-m", "u:nobody:r-x", folder)  # a prior entry that must survive
        before = self.sudo("getfacl", "-p", folder, secret)
        self.add(first, repo, "--write", folder, "--docker", "--outbound", "web")
        user = self.local(first)["record"]["request"]["user"]
        self.add(second, repo, "--existing-user", user, "--read", folder, "--docker", "--outbound", "web")
        self.shared_user, self.shared_names, self.shared_before = user, (first, second), before
        for name, access in ((first, {"write": folder}), (second, {"read": folder})):
            self.wait_online(name)
            self.job(name, expect_user=user, denied=secret, docker="true", outbound="true", **access)

    def ssh_denied(self, user=None):
        """SSH and SFTP refuse the runner user even with a valid key, because of the manager's DenyGroups policy."""
        user = user or self.shared_user
        if sys.platform == "darwin":
            home = self.sudo("dscl", ".", "-read", f"/Users/{user}", "NFSHomeDirectory").split()[-1]
        else:
            home = self.sudo("getent", "passwd", user).split(":")[5]
        keys = Path(tempfile.mkdtemp(prefix="ssh-")) / "key"
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(keys)], check=True)
        self.sudo("install", "-d", "-o", user, "-m", "700", f"{home}/.ssh")
        self.sudo("install", "-o", user, "-m", "600", f"{keys}.pub", f"{home}/.ssh/authorized_keys")
        since = time.strftime("%Y-%m-%d %H:%M:%S")
        opts = ["-v", "-i", str(keys), "-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=no", "-o", "UserKnownHostsFile=/dev/null",
                "-o", "ConnectTimeout=20"]
        for cmd in (["ssh", *opts, f"{user}@127.0.0.1", "true"], ["sftp", *opts, "-b", "-", f"{user}@127.0.0.1"]):
            done = subprocess.run(cmd, input="ls\n", capture_output=True, text=True, timeout=60)
            shown = [l for l in done.stderr.splitlines() if not l.startswith("debug") or "Server accepts key" in l or "Authentications" in l]
            self.note(f"$ {cmd[0]} -i KEY -o BatchMode=yes {user}@127.0.0.1\n" + "\n".join(shown) + f"\n(exit {done.returncode})")
            if done.returncode == 0:
                raise Failed(f"{cmd[0]} logged in as {user}")
            if "Server accepts key" in done.stderr:
                raise Failed(f"sshd accepted {user}'s key; the denial came from somewhere else than the manager's policy")
        # The system daemon, as the product checks it. OpenSSH 10 (macOS 26 on Apple Silicon) prints keys capitalized.
        effective = self.sudo("/usr/sbin/sshd", "-T", "-C", f"user={user},host=localhost,addr=127.0.0.1")
        policy = [l for l in effective.splitlines() if l.lower().startswith("denygroups")]
        self.note("/usr/sbin/sshd -T: " + ("; ".join(policy) or f"no denygroups in {len(effective.splitlines())} lines"))
        if not any("ghrm-nologin" in l for l in policy):
            raise Failed("sshd's effective configuration does not deny the manager's group")
        if sys.platform.startswith("linux"):
            log = "\n".join(l for l in self.sudo("journalctl", "--no-pager", "-o", "cat", "--since", since).splitlines() if user in l)
            self.note(log.strip())
            if "DenyGroups" not in log:
                raise Failed("sshd did not name the manager's DenyGroups policy as the reason")
        if subprocess.run(["sudo", "-n", "-u", user, "sudo", "-n", "true"], capture_output=True).returncode == 0:
            raise Failed(f"{user} can use sudo")

    def windows_standard_account(self):
        """A standard account's request raises the real UAC credential prompt on the secure desktop. Nobody can
        answer it on a hosted machine, so it is cancelled: the CLI must say so and nothing may change."""
        name = self.prefix + "r"
        script = r"""
$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:ProgramFiles 'GHRM standard account test'
Copy-Item -Recurse -Force (Split-Path $env:GHRM_CLI) $dir
$secret = ConvertTo-SecureString ('Std-' + [guid]::NewGuid().ToString('N') + 'aA1!') -AsPlainText -Force
New-LocalUser -Name ghrmstd -Password $secret -PasswordNeverExpires | Out-Null
try {
  $out = 'C:\Users\Public\ghrmstd-out.txt'
  Remove-Item $out -ErrorAction SilentlyContinue
  $credential = New-Object System.Management.Automation.PSCredential('ghrmstd', $secret)
  $command = "whoami > '$out'; whoami /groups | Select-String 'Mandatory Label' >> '$out'; & '$dir\ghrunner.exe' runner stop $env:GHRM_NAME *>> '$out'; 'exit=' + `$LASTEXITCODE >> '$out'"
  $start = Get-Date
  Start-Process -FilePath pwsh -Credential $credential -LoadUserProfile -Wait -WorkingDirectory 'C:\Users\Public' -ArgumentList '-NoProfile', '-Command', $command
  'waited ' + [int]((Get-Date) - $start).TotalSeconds + 's for the prompt'
  Get-Content $out
} finally {
  Remove-LocalUser ghrmstd -ErrorAction SilentlyContinue
  Remove-Item -Recurse -Force $dir -ErrorAction SilentlyContinue
}
"""
        self.note("# standard account ghrmstd runs: ghrunner runner stop " + name)
        done = subprocess.run(["pwsh", "-NoProfile", "-Command", script], capture_output=True, text=True, timeout=900,
                              env={**os.environ, "GHRM_CLI": self.cli, "GHRM_NAME": name})
        out = redact(done.stdout + done.stderr)
        self.note(out.rstrip() + f"\n(exit {done.returncode})")
        if done.returncode != 0 or "\\ghrmstd" not in out.lower() or "Medium Mandatory Level" not in out:
            raise Failed("the request did not run as a standard account")
        if "administrator authorization was cancelled" not in out or "exit=0" in out:
            raise Failed("an unapproved UAC prompt did not end in a refusal")
        if not self.local(name)["service"]["running"]:
            raise Failed("the runner stopped although nobody approved the UAC prompt")
        self.wait_online(name)

    def windows_standard_account_approved(self):
        """A throwaway administrator approves a standard account's real UAC prompt from the secure desktop.
        The helper must act for the standard account, not the approver: refused without a role, allowed with one."""
        name, base = self.prefix + "r", r"C:\ProgramData\ghrm-uac"
        env = {**os.environ, "GHRM_CLI": self.cli, "GHRM_NAME": name, "GHRM_BASE": base, "PYTHON": sys.executable,
               "GHRM_APPROVER": str(Path(__file__).with_name("uac_approver.py"))}

        def pwsh(script, timeout=900):
            done = subprocess.run(["pwsh", "-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference = 'Stop'\n" + script],
                                  capture_output=True, text=True, timeout=timeout, env=env)
            out = redact(done.stdout + done.stderr)
            self.note(out.rstrip() + f"\n(exit {done.returncode})")
            if done.returncode != 0:
                raise Failed("fixture failed: " + out.strip().splitlines()[-1] if out.strip() else "fixture failed")
            return out

        def request():
            self.note(f"# standard account ghrmreq runs: ghrunner runner stop {name}; administrator ghrmapr approves the prompt")
            out = pwsh(r"""
$base = $env:GHRM_BASE; $dir = Join-Path $env:ProgramFiles 'GHRM standard account test'
$out = 'C:\Users\Public\ghrmreq-out.txt'
Remove-Item $out, "$base\approver.txt" -ErrorAction SilentlyContinue
$secret = ConvertTo-SecureString ([IO.File]::ReadAllText("$base\ghrmreq")) -AsPlainText -Force
$credential = New-Object System.Management.Automation.PSCredential('ghrmreq', $secret)
$command = "whoami > '$out'; whoami /groups | Select-String 'Mandatory Label' >> '$out'; & '$dir\ghrunner.exe' runner stop $env:GHRM_NAME *>> '$out'; 'exit=' + `$LASTEXITCODE >> '$out'"
$request = Start-Process -FilePath pwsh -Credential $credential -LoadUserProfile -PassThru -WorkingDirectory 'C:\Users\Public' -ArgumentList '-NoProfile', '-Command', $command
$session = (Get-Process -Id $PID).SessionId
& $env:PSEXEC -accepteula -nobanner -s -i $session -x $env:PYTHON -I $env:GHRM_APPROVER "$base\ghrmapr" ghrmapr "$base\approver.txt" 2>&1 | Out-Null
'approver exit ' + $LASTEXITCODE
$request | Wait-Process -Timeout 600
Get-Content "$base\approver.txt"
Get-Content $out
""")
            if "\\ghrmreq" not in out.lower() or "Medium Mandatory Level" not in out:
                raise Failed("the request did not run as a standard account")
            if "approver exit 0" not in out or "pressed Yes" not in out:
                raise Failed("the operator did not approve the UAC prompt")
            return out

        def audited():
            entries = self.admin_json("audit", "list")
            entries = entries.get("entries", entries) if isinstance(entries, dict) else entries
            return [(e["op"], e["result"]) for e in entries if e.get("actor", "").lower().rsplit("\\", 1)[-1] == "ghrmreq"]

        pwsh(r"""
$base = $env:GHRM_BASE
New-Item -ItemType Directory -Force $base | Out-Null
icacls $base /inheritance:r /grant:r 'SYSTEM:(OI)(CI)F' 'Administrators:(OI)(CI)F' | Out-Null
Copy-Item -Recurse -Force (Split-Path $env:GHRM_CLI) (Join-Path $env:ProgramFiles 'GHRM standard account test')
foreach ($u in 'ghrmreq', 'ghrmapr') {
  $pw = 'Uac-' + [guid]::NewGuid().ToString('N') + 'aA1!'
  New-LocalUser -Name $u -Password (ConvertTo-SecureString $pw -AsPlainText -Force) -PasswordNeverExpires | Out-Null
  [IO.File]::WriteAllText("$base\$u", $pw)
}
Add-LocalGroupMember -Group Administrators -Member ghrmapr
'created standard account ghrmreq and administrator ghrmapr; their passwords are readable by SYSTEM and Administrators only'
""")
        granted = False
        try:
            out = request()
            if "belongs to another user of this computer" not in out or "exit=0" in out:
                raise Failed("approved without a role, the helper did not refuse a runner the account does not own")
            if not self.local(name)["service"]["running"]:
                raise Failed("the runner stopped for an account without a role")
            self.run("access", "grant", "operator", "--user", "ghrmreq", elevated=True)
            granted = True
            out = request()
            if "exit=0" not in out:
                raise Failed("approved with the operator role, the stop failed")
            if self.local(name)["service"]["running"]:
                raise Failed("the CLI reported success but the runner still runs")
            mine = audited()
            self.note(f"audit entries for ghrmreq: {mine}")
            if ("control", "ok") not in mine or not any(op == "control" and r != "ok" for op, r in mine):
                raise Failed(f"the audit trail misses the standard account's refusal or stop: {mine}")
        finally:
            if granted:
                self.run("access", "revoke", "operator", "--user", "ghrmreq", elevated=True, check=False)
            left = pwsh(r"""
foreach ($u in 'ghrmreq', 'ghrmapr') {
  Get-CimInstance Win32_UserProfile | Where-Object { (Split-Path $_.LocalPath -Leaf) -like "$u*" } | Remove-CimInstance -ErrorAction SilentlyContinue
  Remove-LocalUser $u -ErrorAction SilentlyContinue
}
Remove-Item -Recurse -Force $env:GHRM_BASE, (Join-Path $env:ProgramFiles 'GHRM standard account test'), 'C:\Users\Public\ghrmreq-out.txt' -ErrorAction SilentlyContinue
'left: users ' + @(Get-LocalUser | Where-Object Name -in 'ghrmreq', 'ghrmapr').Count + ', files ' + @(Test-Path $env:GHRM_BASE).Where({ $_ }).Count + ', helpers ' + @(Get-Process ghrunner -ErrorAction SilentlyContinue | Where-Object Path -like '*GHRM standard account test*').Count + ', psexec services ' + @(Get-Service PSEXESVC -ErrorAction SilentlyContinue).Count
""")
        if "left: users 0, files 0, helpers 0, psexec services 0" not in left:
            raise Failed("cleanup left something behind: " + left.strip().splitlines()[-1])
        self.run("runner", "start", name, elevated=True)
        self.wait_online(name)

    def ssh_denied_repo_runner(self):
        self.ssh_denied(self.local(self.prefix + "r")["record"]["request"]["user"])

    def journal_fails_closed(self):
        """An unreadable peer journal stops removal before anything shared changes; a backup restores it."""
        first, second = self.shared_names
        backup = Path(tempfile.mkdtemp(prefix="state-")) / "state.grmstate"
        phrase = "acceptance " + hashlib.sha256(os.urandom(16)).hexdigest()[:16]
        # Backups are for administrators; on Linux that is the sudo group. GitHub's runner account only has a
        # sudoers entry, so the manager rightly refuses it until it is an administrator the usual Ubuntu way.
        self.sudo("usermod", "-aG", "sudo", os.environ.get("USER") or "runner")
        self.run("backup", "runners", str(backup), elevated=True, secret_input=f"{phrase}\n{phrase}\n")
        if any(word.encode() in backup.read_bytes() for word in (first, second, self.shared_user, "/srv/ghrm-shared")):
            raise Failed("the runner state backup is readable without the passphrase")
        journal = f"/opt/github-runner-manager/state/journal/{second}.json"
        self.sudo("sh", "-c", f"printf '{{' > {journal}")
        code, _ = self.run("runner", "remove", first, "--unregister", "--delete-workspace", "--delete-user", "--yes",
                           elevated=True, check=False)
        if code == 0 or "cannot be read" not in self.last:
            raise Failed("removal went ahead with an unreadable peer journal")
        if not self.local(first)["service"]["running"]:
            raise Failed("the refused removal stopped the runner")
        self.wait_online(second)
        self.job(second, expect_user=self.shared_user, read="/srv/ghrm-shared")
        self.sudo("mv", journal, journal + ".damaged")  # the documented recovery: set the damaged journal aside
        report = self.run("backup", "restore-runners", str(backup), elevated=True, secret_input=phrase + "\n")[1]
        if second not in json.loads(report[report.index("{"):])["restored"]:
            raise Failed("the backup did not restore the missing journal")
        self.sudo("rm", "-f", journal + ".damaged")

    def shared_removal(self):
        """Removing one runner keeps the user, grant, Docker and policies the other needs; the last restores everything."""
        first, second = self.shared_names
        self.remove(first)
        if not self.sudo("getent", "passwd", self.shared_user):
            raise Failed("the shared user was deleted while another runner uses it")
        self.wait_online(second)
        self.job(second, expect_user=self.shared_user, read="/srv/ghrm-shared", denied="/srv/ghrm-private",
                 docker="true", outbound="true")
        self.remove(second)
        after = self.sudo("getfacl", "-p", "/srv/ghrm-shared", "/srv/ghrm-private")
        if after != self.shared_before:
            raise Failed("folder permissions differ after the last runner:\n" + self.shared_before + "\n---\n" + after)
        if subprocess.run(["getent", "passwd", self.shared_user], capture_output=True).returncode == 0:
            raise Failed("the user outlived its last runner")
        if Path("/etc/ssh/sshd_config.d/00-github-runner-manager.conf").exists():
            raise Failed("the SSH policy outlived the last restricted runner")
        tables = self.sudo("nft", "list", "tables")
        if "github" in tables or "runner" in tables:
            raise Failed("the outbound rules outlived the runner: " + tables)

    # Roles, audit trail, key rotation, reconfigure, clone, fleet, bulk and monitoring (Linux)

    def admin_json(self, *args):
        _, out = self.run(*args, elevated=True)
        return json.loads(out[out.index(next(c for c in out if c in "[{")):])

    def as_user(self, user, *args):
        """The CLI as another person, in a terminal, typing that person's password at sudo's prompt."""
        password = self.people[user]
        self.note(f"$ (as {user}) ghrunner {shlex.join(args)}")
        done = subprocess.run(["sudo", "-n", "-u", user, "-H", "script", "-qec", shlex.join([self.cli, *args]), "/dev/null"],
                              input=password + "\n", capture_output=True, text=True, timeout=600)
        out = (done.stdout + done.stderr).replace("\r\n", "\n").replace(password, "[typed]")
        self.note(out.rstrip() + f"\n(exit {done.returncode})")
        return done.returncode, out

    def ops_runner(self):
        name = self.prefix + "o"
        self.sudo("usermod", "-aG", "sudo", os.environ.get("USER") or "runner")  # an administrator the usual Ubuntu way
        self.add(name, f"https://github.com/{self.repo}")
        self.wait_online(name)

    def roles(self):
        """An operator controls every runner but cannot hand out roles; a viewer changes nothing; both are audited."""
        name = self.prefix + "o"
        self.people = {}
        for person in ("ghrmop", "ghrmview"):
            self.people[person] = "Pw-" + os.urandom(12).hex()
            self.sudo("useradd", "-m", "-s", "/bin/bash", person)
            subprocess.run(["sudo", "-n", "chpasswd"], input=f"{person}:{self.people[person]}\n", text=True,
                           check=True, capture_output=True)
        self.run("access", "grant", "operator", "--user", "ghrmop", elevated=True)
        self.run("access", "grant", "viewer", "--user", "ghrmview", elevated=True)
        rules = self.sudo("cat", "/etc/sudoers.d/github-runner-manager")
        self.sudo("visudo", "-cf", "/etc/sudoers.d/github-runner-manager")
        uid = lambda user: self.sudo("id", "-u", user).strip()
        if f"#{uid('ghrmop')} ALL=(root)" not in rules or f"#{uid('ghrmview')}" in rules:
            raise Failed("the sudoers rule does not match the roles:\n" + rules)
        code, _ = self.as_user("ghrmop", "runner", "restart", name)
        if code != 0:
            raise Failed("the operator could not restart another person's runner")
        code, out = self.as_user("ghrmop", "access", "grant", "admin", "--user", "ghrmop")
        if code == 0 or "role does not allow access" not in out:
            raise Failed("the operator could grant itself a role")
        code, _ = self.as_user("ghrmview", "runner", "stop", name)
        if code == 0 or not self.local(name)["service"]["running"]:
            raise Failed("the viewer could stop a runner")
        entries = self.admin_json("audit", "list")
        entries = entries.get("entries", entries) if isinstance(entries, dict) else entries
        mine = [(e["actor"], e["op"], e["result"]) for e in entries if e.get("actor") == "ghrmop"]
        if ("ghrmop", "control", "ok") not in mine or ("ghrmop", "access", "failed") not in mine:
            raise Failed(f"the audit trail misses the operator's restart or refusal: {mine}")
        for person, role in (("ghrmop", "operator"), ("ghrmview", "viewer")):
            self.run("access", "revoke", role, "--user", person, elevated=True)
        code, _ = self.as_user("ghrmop", "runner", "restart", name)
        if code == 0:
            raise Failed("the operator kept control after the role was revoked")

    def audit_tamper(self):
        """audit verify passes, fails on an edited entry, and passes again once the entry is restored."""
        log = "/opt/github-runner-manager/state/journal/audit/audit.log"
        self.run("audit", "verify", elevated=True)
        self.sudo("cp", "-p", log, log + ".orig")
        self.sudo("sed", "-i", '1s/"result":"ok"/"result":"failed"/', log)
        code, _ = self.run("audit", "verify", elevated=True, check=False)
        self.sudo("mv", log + ".orig", log)
        if code == 0:
            raise Failed("audit verify accepted an edited entry")
        self.run("audit", "verify", elevated=True)

    def key_rotation(self):
        self.run("backup", "rotate-key")
        for attempt in range(3):  # GitHub sometimes answers 5xx; the rotated key is what is being checked
            code, _ = self.run("account", "verify", "--account", self.account, check=False)
            if code == 0 or "GitHub API HTTP 5" not in self.last or attempt == 2:
                break
            time.sleep(15)
        if code != 0:
            raise Failed("the account does not work after the key rotation")
        self.run("database", "check")

    def reconfigure_clone(self):
        """Reconfigure grants a folder in place and takes it back exactly; a clone copies the settings."""
        name, clone = self.prefix + "o", self.prefix + "c"
        folder, secret = "/srv/ghrm-op-read", "/srv/ghrm-op-secret"
        for f in (folder, secret):
            self.sudo("install", "-d", "-m", "700", f)
            self.sudo("sh", "-c", f"echo data > {f}/file")
        before = self.sudo("getfacl", "-p", folder, secret)
        self.run("runner", "reconfigure", name, "--read", folder, elevated=True)
        user = self.local(name)["record"]["request"]["user"]
        self.wait_online(name)
        self.job(name, expect_user=user, read=folder, denied=secret)
        self.created.append(clone)
        self.run("runner", "clone", name, "--name", clone, "--yes", elevated=True)
        cloned = self.local(clone)["record"]["request"]
        if (cloned["user"] == user or cloned.get("folders") != [{"path": folder, "access": "read"}]
                or cloned.get("labels") != [name]):
            raise Failed(f"the clone did not get its own user and the source's folders and labels: {cloned}")
        self.wait_online(clone)
        # The copied label would let jobs land on either runner; give the clone its own, on GitHub too.
        self.run("runner", "reconfigure", clone, "--labels", clone, elevated=True)
        labels = [l["name"] for l in self.github_runners()[clone]["labels"]]
        if clone not in labels or name in labels:
            raise Failed(f"GitHub shows the clone's labels as {labels}")
        self.job(clone, expect_user=cloned["user"], read=folder, denied=secret)
        self.ops_before = before

    def bulk_and_monitor(self):
        names = [self.prefix + "o", self.prefix + "c"]
        self.run("runner", "bulk", "stop", *names, elevated=True)
        if any(self.local(n)["service"]["running"] for n in names):
            raise Failed("bulk stop left a runner running")
        code, out = self.run("monitor", "--fail-on-alert", check=False)
        alerts = json.loads(out[out.index("{"):])["alerts"]
        if code == 0 or not all(any(n in a["name"] + a["detail"] for a in alerts) for n in names):
            raise Failed(f"monitor did not alert on the stopped runners: {alerts}")
        self.run("runner", "bulk", "start", "--all", elevated=True)
        for n in names:
            self.wait_online(n)
        report = self.json("monitor", "--github", "--account", self.account)
        stale = [a for a in report["alerts"] if any(n in a["name"] + a["detail"] for n in names)]
        if stale:
            raise Failed(f"monitor still alerts on started runners: {stale}")

    def fleet(self):
        """Export plans as unchanged; dropping the clone with prune plans and applies exactly its removal."""
        name, clone = self.prefix + "o", self.prefix + "c"
        folder = Path(tempfile.mkdtemp(prefix="fleet-"))
        _, out = self.run("fleet", "export")
        exported = json.loads(out[out.index("{"):])
        (folder / "same.json").write_text(json.dumps(exported))
        plan = self.json("fleet", "plan", str(folder / "same.json"))
        if any(c["action"] != "unchanged" for c in plan if c["runner"] in (name, clone)):
            raise Failed(f"an exported fleet does not plan as unchanged: {plan}")
        exported["runners"] = [r for r in exported["runners"] if r["name"] != clone]
        exported["prune"] = True
        (folder / "pruned.json").write_text(json.dumps(exported))
        plan = self.json("fleet", "plan", str(folder / "pruned.json"))
        actions = {c["runner"]: c["action"] for c in plan if c["runner"] in (name, clone)}
        if actions != {name: "unchanged", clone: "remove"}:
            raise Failed(f"pruning plans {actions}")
        self.run("fleet", "apply", str(folder / "pruned.json"), "--yes", elevated=True)
        self.created.remove(clone)
        # The record stays while the user and workspace setup created remain (remove --delete-user takes them).
        left = [s["record"] for s in self.json("runner", "list") if s["record"]["request"]["name"] == clone]
        if any(r.get("installed") or r.get("registered") for r in left):
            raise Failed(f"fleet apply left the pruned runner installed or registered: {left}")
        if clone in self.github_runners():
            raise Failed("fleet apply left the pruned runner registered on GitHub")

    def ops_removal(self):
        name = self.prefix + "o"
        self.run("runner", "reconfigure", name, "--no-folders", elevated=True)
        after = self.sudo("getfacl", "-p", "/srv/ghrm-op-read", "/srv/ghrm-op-secret")
        if after != self.ops_before:
            raise Failed("folder permissions differ after reconfigure --no-folders:\n" + self.ops_before + "\n---\n" + after)
        self.remove(name)

    # Desktop click-through: the installed app, driven through the platform's accessibility API.
    # A throwaway folder pair proves the grant on every platform; both runners are removed in the app.

    def folders(self):
        root = {"win32": "C:\\", "darwin": "/Users/Shared/"}.get(sys.platform, "/srv/")
        return root + "ghrm-desk-read", root + "ghrm-desk-denied"

    def private_folder(self, path):
        if sys.platform == "win32":
            os.makedirs(path, exist_ok=True)
            Path(path, "file").write_text("data")
            # A protected ACL with only Administrators and SYSTEM, read back: on Windows 11 `icacls /inheritance:r`
            # left Authenticated Users with Modify, which made every folder test meaningless.
            script = (
                "$ErrorActionPreference = 'Stop'; $acl = Get-Acl -LiteralPath $env:GHRM_PATH; $acl.SetAccessRuleProtection($true, $false); "
                "foreach ($r in @($acl.Access)) { [void]$acl.RemoveAccessRuleSpecific($r) }; "
                "foreach ($sid in 'S-1-5-32-544', 'S-1-5-18') { $acl.AddAccessRule((New-Object System.Security.AccessControl.FileSystemAccessRule("
                "(New-Object System.Security.Principal.SecurityIdentifier $sid), 'FullControl', 'ContainerInherit,ObjectInherit', 'None', 'Allow'))) }; "
                "Set-Acl -LiteralPath $env:GHRM_PATH -AclObject $acl; "
                "(Get-Acl -LiteralPath $env:GHRM_PATH).Access | ForEach-Object { $_.IdentityReference.Translate([System.Security.Principal.SecurityIdentifier]).Value }")
            done = subprocess.run(["powershell", "-NoProfile", "-NonInteractive", "-Command", script],
                                  # PowerShell 7's module path in the environment keeps Windows PowerShell from loading Get-Acl
                                  env={**{k: v for k, v in os.environ.items() if k.upper() != "PSMODULEPATH"}, "GHRM_PATH": path},
                                  capture_output=True, text=True)
            if done.returncode != 0:
                raise Failed(f"fixture: could not protect {path}: {done.stderr.strip()[-1500:]}")
            sids = set(done.stdout.split())
            self.note(f"# fixture: {path} allows only {sorted(sids)}")
            if sids != {"S-1-5-32-544", "S-1-5-18"}:
                raise Failed(f"fixture: {path} still allows {sorted(sids)}")
        else:
            self.sudo("install", "-d", "-m", "700", path)
            self.sudo("sh", "-c", f"echo data > {path}/file")

    def acl(self, *paths):
        if sys.platform == "win32":
            return "".join(subprocess.run(["icacls", p], capture_output=True, text=True, check=True).stdout for p in paths)
        return self.sudo("ls", "-led", *paths) if sys.platform == "darwin" else self.sudo("getfacl", "-p", *paths)

    def user_exists(self, user):
        cmd = {"win32": ["net", "user", user], "darwin": ["dscl", ".", "-read", f"/Users/{user}"]}.get(sys.platform, ["id", user])
        return subprocess.run(cmd, capture_output=True).returncode == 0

    def admin_prompts(self):
        """macOS asks for an administrator's name and password in the SecurityAgent dialog. A person would type
        theirs; here a throwaway administrator's are typed into that same dialog, and each answer is counted."""
        user, password = "ghrmauth", "Acc-" + os.urandom(12).hex()
        self.note("# fixture: a throwaway administrator ghrmauth answers macOS administrator prompts")
        # Disposable host: the random password is in this one argument list, never in the transcript.
        subprocess.run(["sudo", "-n", "sysadminctl", "-addUser", user, "-password", password, "-admin"],
                       check=True, capture_output=True)
        self.auth_user, self.prompts, self.stop_prompts = user, 0, threading.Event()
        if platform.machine() == "x86_64":
            # Intel images: SecurityAgent's window is closed to accessibility (AX error -25204, System Events sees
            # no window), so approve the same right with an authorization rule, as Linux does with polkit.
            self.note("# fixture: system.privilege.admin set to allow (Intel: the SecurityAgent dialog cannot be reached)")
            self.auth_rule = subprocess.run(["sudo", "-n", "security", "authorizationdb", "read", "system.privilege.admin"],
                                            capture_output=True, check=True).stdout
            subprocess.run(["sudo", "-n", "security", "authorizationdb", "write", "system.privilege.admin", "allow"],
                           check=True, capture_output=True)
            return
        script = ["-e", 'tell application "System Events" to tell process "SecurityAgent"',
                  "-e", 'set value of text field 1 of window 1 to (system attribute "GHRM_U")',
                  "-e", 'set value of text field 2 of window 1 to (system attribute "GHRM_P")',
                  "-e", 'click button "OK" of window 1', "-e", "end tell"]
        env = {**os.environ, "GHRM_U": user, "GHRM_P": password}

        def answer():
            while not self.stop_prompts.is_set():
                if subprocess.run(["pgrep", "-x", "SecurityAgent"], capture_output=True).returncode == 0:
                    time.sleep(1.5)
                    if subprocess.run(["osascript", *script], env=env, capture_output=True).returncode == 0:
                        self.prompts += 1
                        time.sleep(3)
                time.sleep(1)
        threading.Thread(target=answer, daemon=True).start()

    # Interactive CLI Manager (manager suite)

    def manager(self):
        return Terminal(self, self.cli, "manager")

    def manager_quit(self, t):
        t.type("q")
        t.expect("Bye.")
        if t.close() != 0:
            raise Failed("the manager did not exit cleanly")

    def manager_runner(self, t, name):
        t.pick("Runners on this computer")
        t.pick(name)

    def manager_add(self):
        name = self.prefix + "m"
        self.created.append(name)
        t = self.manager()
        t.expect("· account ")  # the saved account was chosen for the session (not "· no account")
        t.pick("Add a runner")
        t.expect("Credential")
        menu = t.expect(t.PROMPT)
        choice = re.search(r"^\s*(\d+)  Use the saved account ", menu, re.M)
        if not choice:
            raise Failed("the saved account is not offered:\n" + menu)
        t.type(choice.group(1))
        t.pick("Enter a URL")
        t.answer("Repository or organization URL", f"https://github.com/{self.repo}")
        t.answer("Runner name", name)
        t.answer("Extra labels", name)
        t.answer("Just-in-time", "")
        t.answer("Start when the computer starts?", "")
        t.answer("Ephemeral", "")
        t.answer("automatic updates?", "")
        t.pick("A new dedicated non-admin user (recommended)")
        t.answer("New user name", "")
        t.pick("Restricted: no login, SSH or sudo, sandboxed service (recommended)")
        t.answer("Work folder", "")
        t.answer("Extra folder the runner can use", "")
        t.pick("No Docker")
        t.answer("Only allow DNS, HTTP and HTTPS ports out", "")
        review = t.expect("Set up this runner? (y/N): ")
        if "Review:" not in review:
            raise Failed("no review before setup")
        t.type("y")
        t.expect("Done.", timeout=1200)
        self.manager_quit(t)
        status = self.local(name)
        if not status["service"]["running"] or status["record"]["request"]["profile"] not in ("", "restricted"):
            raise Failed(f"after setup: {status['service']} {status['record']['request'].get('profile')}")
        self.wait_online(name)
        self.job(name, expect_user=status["record"]["request"]["user"])

    def manager_stop_start(self):
        name = self.prefix + "m"
        t = self.manager()
        self.manager_runner(t, name)
        for action, running in (("Stop", False), ("Start", True)):
            t.pick(action)
            t.answer("Apply this change? (y/N): ", "y")
            t.expect("Done.", timeout=600)
            if self.local(name)["service"]["running"] != running:
                raise Failed(f"after {action} the service running state is not {running}")
        t.pick("Status")
        t.expect("runner version: ")
        t.type("b")
        self.manager_quit(t)
        self.wait_online(name)
        self.job(name)

    def manager_remove(self):
        name = self.prefix + "m"
        t = self.manager()
        self.manager_runner(t, name)
        t.pick("Remove from this computer")
        t.answer("Also remove it from GitHub (unregister)? (Y/n): ", "")
        while True:
            seen = t.expect("Also delete the work folder", "Also delete the user", "unregister it on GitHub? (y/N): ")
            if seen.endswith("(y/N): "):
                break
            t.expect("(y/N): ")
            t.type("y")
        t.type("y")
        t.expect("Done.", timeout=900)
        self.manager_quit(t)  # removal closed the runner's menu: back at the list
        self.created.remove(name)
        if any(s["record"]["request"]["name"] == name for s in self.json("runner", "list")):
            raise Failed(f"{name} is still listed after removal")
        if name in self.github_runners():
            raise Failed(f"{name} is still registered on GitHub after removal")

    def manager_boundaries(self):
        # Scripts keep the plain commands: JSON out, no questions, unchanged exit codes.
        if not isinstance(self.json("runner", "list"), list):
            raise Failed("runner list is not a JSON list")
        plan = self.json("runner", "add", "--url", f"https://github.com/{self.repo}", "--name", self.prefix + "z", "--dry-run")
        if not plan.get("review"):
            raise Failed("runner add --dry-run gave no review")
        code, _ = self.run("manager", check=False)
        if code != 2 or "interactive terminal" not in self.last:
            raise Failed(f"manager without a terminal: exit {code}")
        # Never elevated: run as root it refuses and changes nothing.
        t = Terminal(self, "/usr/bin/sudo", "-n", self.cli, "manager")
        t.expect("regular user", trouble=False)
        if t.close() != 2:
            raise Failed("the manager ran as root")
        # Ctrl-C at a menu leaves; Ctrl-D (end of input) too.
        t = self.manager()
        t.expect(t.PROMPT)
        os.write(t.fd, b"\x03")
        if t.close() != 130:
            raise Failed("Ctrl-C did not leave the manager")
        t = self.manager()
        t.expect(t.PROMPT)
        os.write(t.fd, b"\x04")
        t.expect("Bye.")
        if t.close() != 0:
            raise Failed("Ctrl-D did not leave the manager cleanly")

    def desktop_start(self):
        sys.path.insert(0, str(Path(__file__).resolve().parent))
        import desktop_ui
        exe, cli = Path(self.desktop), Path(self.cli)
        self.facts = {"desktop": str(exe), "desktop_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
                      "cli_sha256": hashlib.sha256(cli.read_bytes()).hexdigest()}
        self.note(f"Desktop {exe} sha256 {self.facts['desktop_sha256']}\nCLI {cli} sha256 {self.facts['cli_sha256']}")
        if sys.platform == "darwin":
            self.admin_prompts()
        if sys.platform == "win32":  # hosted Windows 11 shows its first-run privacy page, which takes the keyboard focus
            self.note("# fixture: turn off and close Windows' first-run privacy page (WWAHost)")
            subprocess.run(["reg", "add", r"HKLM\SOFTWARE\Policies\Microsoft\Windows\OOBE", "/v", "DisablePrivacyExperience",
                            "/t", "REG_DWORD", "/d", "1", "/f"], check=True, capture_output=True)
            subprocess.run(["taskkill", "/F", "/IM", "WWAHost.exe"], capture_output=True)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("ACCEPTANCE_", "GH_TOKEN"))}
        self.app_log = tempfile.TemporaryFile("w+")
        self.app = subprocess.Popen([str(exe)], env=env, stdin=subprocess.DEVNULL, stdout=self.app_log, stderr=subprocess.STDOUT)
        self.ui = desktop_ui.connect(self.app.pid, timeout=120)
        version = re.search(r"\d+\.\d+\.\d+\S*", self.run("version")[1])
        if version:  # the window names the build it is
            self.ui.wait_text(re.escape(version.group(0)))
            self.facts["version"] = version.group(0)

    def desktop_menu(self, name, item):
        # A menu button: AX calls it a pop-up button, AT-SPI a push button or combo box; the name is the same.
        self.ui.close_menus()  # one left open would be closed, not opened, by pressing Actions
        self.ui.click(None, "Actions", within=("group", "Actions for " + name))
        self.ui.click("menuitem", item)
        if self.ui.last_press:
            self.note(f"# {item}: keyboard focus went {' > '.join(self.ui.last_press)}")
            self.ui.last_press = None

    def until(self, what, check, timeout=240):
        deadline = time.monotonic() + timeout
        while True:
            value = check()
            if value:
                return value
            if time.monotonic() > deadline:
                raise Failed(what)
            time.sleep(4)

    def desktop_setup(self, name, token=False, folder=None):
        """The Add runner wizard, from the target to the finished setup."""
        ui = self.ui
        if token:  # the first screen, with no runner and no account, offers both ways in
            ui.click("button", "Add runner with a token")
            ui.wait("radio", re.compile("^Paste a registration token"))
        else:  # Runners on GitHub has its own Add runner; it opens the same wizard
            ui.click("button", "Runners on GitHub")
            ui.click("button", "Add runner")
            ui.click("radio", "Use a saved account")
        ui.fill("Repository or organization URL", f"https://github.com/{self.repo}")
        ui.click("button", "Next")
        ui.fill("Runner name", name)
        ui.fill("Extra labels (optional)", name)
        ui.click("checkbox", "Turn off the runner’s automatic updates")
        ui.click("button", "Next")
        ui.wait_text("A new dedicated user")
        ui.click("button", "Next")  # folders, Docker and network
        ui.wait("button", "Add folder")
        if folder:
            ui.click("button", "Add folder")
            ui.fill("Folder 1", folder)  # access defaults to read
        ui.click("button", "Next")
        if token:
            secret = self.api(f"repos/{self.repo}/actions/runners/registration-token", "POST")["token"]
            ui.fill("Registration token", secret, secret=True)
            del secret
        self.created.append(name)
        ui.click("button", "Set up runner", timeout=120)
        ui.wait_text("The runner is set up and connected to GitHub", timeout=1500, fail="Setup didn’t finish")
        ui.click("button", "Done")
        status = self.local(name)
        if not status["service"]["running"] or not status["service"]["start_at_boot"]:
            raise Failed(f"service state after setup: {status['service']}")
        self.wait_online(name)
        return status["record"]["request"]["user"]

    def desktop_token_runner(self):
        read, denied = self.folders()
        for folder in (read, denied):
            self.private_folder(folder)
        self.desktop_acl = self.acl(read, denied)
        name = self.prefix + "t"
        user = self.desktop_setup(name, token=True, folder=read)
        self.job(name, expect_user=user, read=read, denied=denied)

    def desktop_controls(self):
        name = self.prefix + "t"
        # Each change shows what it does first, then runs from the dialog's button.
        for item, button, running, boot, shown in (
                ("Stop…", "Stop service", False, True, "Stopped"), ("Start…", "Start service", True, True, "Running"),
                ("Restart…", "Restart service", True, True, "Running"),
                ("Don’t start at boot…", "Don’t start at boot", True, False, "Doesn’t start at boot"),
                ("Start at boot…", "Start at boot", True, True, "Starts at boot")):
            self.desktop_menu(name, item)
            self.ui.click("button", button, timeout=120)
            try:
                self.until(f"after {item} the service is not running={running} start_at_boot={boot}", lambda: (
                    lambda s: s["running"] == running and s["start_at_boot"] == boot)(self.local(name)["service"]))
            except Failed as err:
                raise Failed(f"{err}; the app shows: {self.ui.text()[-1200:]}") from err
            self.ui.wait_text(shown)
        self.wait_online(name)
        self.job(name)

    def desktop_logs_and_controls(self):
        name = self.prefix + "t"
        self.desktop_menu(name, "Logs")
        text = self.ui.wait_text("Tokens are removed", timeout=300, fail="Couldn’t read logs")
        body = text[text.index("Tokens are removed"):]
        if "No log lines yet" in body or len(body) < 200:
            raise Failed("the Logs dialog shows no runner log lines")
        if SECRET.search(body):
            raise Failed("the Logs dialog shows something shaped like a token")
        self.note("Logs dialog (excerpt):\n" + redact(body[:1200]))
        self.ui.click("button", "Close")
        # Security controls are in the runner's details, under Access and security.
        self.ui.click("button", name)
        self.ui.wait(None, "Access and security")
        tab = self.ui.find("tab", "Access and security") or self.ui.find("radio", "Access and security")
        if tab is None:
            raise Failed("the details view has no Access and security tab; on screen: " + self.ui.text()[-1200:])
        self.ui.press(tab)
        text = self.ui.wait_text("Operating-system user")
        self.note("Access and security of " + name + ":\n" + redact(text[text.index("Operating-system user"):][:2000]))
        self.ui.click("button", "Close")

    def rate_limited(self, deadline, text=None):
        """Release lookups carry no account, and shared hosted addresses use up GitHub's hourly limit for them.
        The app or CLI names the reset time; wait for it once it is within the job's time, then the caller retries."""
        found = re.search(r"used up until (\d\d):(\d\d) UTC", self.ui.text() if text is None else text)
        if not found:
            return False
        now = time.gmtime()
        minutes = ((int(found.group(1)) * 60 + int(found.group(2))) - (now.tm_hour * 60 + now.tm_min)) % 1440
        if minutes > 90:  # GitHub resets hourly: a time this far off has passed, and the message is from the last try
            minutes = 0
        wait = minutes * 60 + 60
        if time.monotonic() + wait > deadline:
            raise Failed(f"GitHub's release lookup limit for this address resets in {wait // 60} minutes, after this job's time")
        self.note(f"GitHub's release lookup limit for this address is used up; waiting {wait // 60} minutes for it to reset")
        time.sleep(wait)
        return True

    def press_until(self, button, done, deadline, timeout=900):
        """Press a dialog's button once and wait until done() holds. Press it again only after GitHub's named
        rate limit has reset; anything else that keeps done() from holding fails with what the dialog shows."""
        self.ui.click("button", button, timeout=300)
        give_up = min(deadline, time.monotonic() + timeout)
        while not done():
            if self.rate_limited(deadline):
                self.ui.click("button", button, timeout=300)
                give_up = min(deadline, time.monotonic() + timeout)
            elif time.monotonic() > give_up:
                raise Failed(f"{button} did not finish; the app shows: {self.ui.text()[-1200:]}")
            time.sleep(5)

    def desktop_versions(self):
        name = self.prefix + "t"
        deadline = time.monotonic() + 4500  # room for one wait on GitHub's hourly release lookup limit
        version = lambda: self.local(name)["record"]["runner_version"]
        self.desktop_menu(name, "Change runner version…")
        self.ui.fill("Version", OLDER)
        self.press_until("Review", lambda: (lambda b: b is not None and self.ui.enabled(b))(self.ui.find("button", "Switch version")), deadline)
        self.press_until("Switch version", lambda: version() == OLDER, deadline)
        self.github_version(name, OLDER)
        self.desktop_menu(name, f"Roll back to {PINNED}…")
        self.press_until("Roll back", lambda: version() == PINNED, deadline)
        self.github_version(name, PINNED)
        self.job(name)

    def desktop_remove(self, name, token=False, unregister=True):
        user = self.local(name)["record"]["request"]["user"]
        self.desktop_menu(name, "Remove…")
        self.ui.wait_text("Remove " + re.escape(name))
        if not unregister:  # checked by default for a registered runner
            self.ui.click("checkbox", "Also remove it from GitHub")
        if token:  # no account yet: the removal token path
            secret = self.api(f"repos/{self.repo}/actions/runners/remove-token", "POST")["token"]
            self.ui.fill("Removal token", secret, secret=True)
            del secret
        self.ui.click("checkbox", re.compile("^Delete the work folder"))
        self.ui.click("checkbox", re.compile("^Delete the user "))
        self.ui.click("button", "Remove runner", timeout=120)
        self.ui.wait_text(r"\bRemoved\.", timeout=900, fail="Removal didn’t finish")
        self.ui.click("button", "Done")
        self.created.remove(name)
        if any(s["record"]["request"]["name"] == name for s in self.json("runner", "list")):
            raise Failed(f"{name} is still listed after removal")
        if unregister and name in self.github_runners():
            raise Failed(f"{name} is still registered on GitHub after removal")
        if not unregister and name not in self.github_runners():
            raise Failed(f"{name} was unregistered although only local removal was chosen")
        if self.user_exists(user):
            raise Failed(f"the user {user} setup created is still there")

    def desktop_remove_token_runner(self):
        self.desktop_remove(self.prefix + "t", token=True)
        after = self.acl(*self.folders())
        if after != self.desktop_acl:
            raise Failed("folder permissions differ after removal:\n" + self.desktop_acl + "\n---\n" + after)

    def desktop_account_runner(self):
        self.add_account()  # with the CLI: the app reads the same profile store
        self.ui.click("button", "Accounts")
        self.ui.click("button", "Refresh")
        name = self.prefix + "a"
        user = self.desktop_setup(name)
        self.job(name, expect_user=user)
        self.desktop_remove(name, unregister=False)
        self.desktop_delete_on_github(name)

    def desktop_delete_on_github(self, name):
        """Runners on GitHub → runner → Delete on GitHub, for a runner whose computer is gone."""
        ui = self.ui
        ui.click("button", "Runners on GitHub")
        ui.click("button", "Enter target manually")
        ui.fill("Owner/repository", self.repo)
        ui.click("button", "List runners")
        ui.click("button", name, timeout=120)
        ui.click("button", "Delete on GitHub…")
        ui.wait_text(re.escape(f"from repository {self.repo} on GitHub?"))
        ui.click("button", "Delete runner")
        deadline = time.monotonic() + 120
        while name in self.github_runners():
            if time.monotonic() > deadline:
                raise Failed(f"{name} is still registered on GitHub after Delete on GitHub")
            time.sleep(5)

    def desktop_stop(self):
        if getattr(self, "stop_prompts", None):
            self.stop_prompts.set()
            self.facts["admin_prompts_answered"] = self.prompts
            subprocess.run(["sudo", "-n", "sysadminctl", "-deleteUser", self.auth_user], capture_output=True)
        if getattr(self, "auth_rule", None):
            self.facts["admin_approval"] = "authorization rule (SecurityAgent unreachable on this image)"
            subprocess.run(["sudo", "-n", "security", "authorizationdb", "write", "system.privilege.admin"],
                           input=self.auth_rule, capture_output=True)
            self.auth_rule = None
        if getattr(self, "app", None):
            self.app.terminate()
            try:
                self.app.wait(20)
            except subprocess.TimeoutExpired:
                self.app.kill()
            self.app_log.seek(0)
            self.note("Desktop app output (last lines):\n" + redact("".join(self.app_log.readlines()[-40:])))

    def cleanup(self):
        self.desktop_stop()
        for name in list(self.created):
            self.run("runner", "remove", name, "--unregister", "--delete-workspace", "--delete-user", "--force", "--yes",
                     elevated=True, check=False)
        # Registrations whose computer side is gone, e.g. after a failed Delete on GitHub step.
        # The prefix is unique to this job, and GitHub may still show a just-stopped runner online.
        for runner in self.api(f"repos/{self.repo}/actions/runners?per_page=100")["runners"]:
            if re.fullmatch(re.escape(self.prefix) + "[a-z]", runner["name"]):
                self.api(f"repos/{self.repo}/actions/runners/{runner['id']}", "DELETE")
        if self.account:
            self.run("account", "remove", self.account, check=False)


def main():
    # The app's text has arrows and quotes that Windows' default console code page cannot print.
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")
    parser = argparse.ArgumentParser()
    parser.add_argument("--cli", required=True)
    parser.add_argument("--repo", required=True, help="OWNER/REPO with the probe workflow")
    parser.add_argument("--prefix", required=True, help="short unique runner name prefix")
    parser.add_argument("--evidence", required=True)
    parser.add_argument("--suite", choices=["native", "recovery", "privilege", "shared", "desktop", "operations", "manager"],
                        default="native")
    parser.add_argument("--desktop", help="the installed Desktop app's executable (desktop suite)")
    args = parser.parse_args()
    if not re.fullmatch(r"[a-z][a-z0-9-]{2,11}", args.prefix):
        parser.error("--prefix: 3-12 lowercase letters, digits or dashes")
    Path(args.evidence).mkdir(parents=True, exist_ok=True)
    d = Driver(args)
    d.note(f"acceptance {args.prefix} on {sys.platform} with {d.run('version')[1].strip()}")
    if args.suite == "desktop":
        if d.step("The installed app opens and names this build", d.desktop_start):
            if d.step("Add runner with a registration token, a read-only folder and an isolated job", d.desktop_token_runner):
                d.step("Status and service controls", d.desktop_controls)
                d.step("Logs and security controls", d.desktop_logs_and_controls)
                d.step("Change the runner version and roll back", d.desktop_versions)
                d.step("Remove with a removal token; folder permissions restored", d.desktop_remove_token_runner)
            d.step("Add runner from Runners on GitHub with a saved account, job, local removal, Delete on GitHub", d.desktop_account_runner)
        ok = False
    else:
        ok = d.step("GitHub App account", d.add_account)
    if ok and args.suite == "native":
        ok = d.step("Repository runner: setup and isolated job", d.repo_runner)
        if ok:
            d.step("Busy guard refuses to stop a running job", d.busy_guard)
            if sys.platform == "darwin":
                d.step("SSH and SFTP are denied to the runner user", d.ssh_denied_repo_runner)
            if sys.platform == "win32":
                d.step("A standard account's unapproved UAC prompt changes nothing", d.windows_standard_account)
                d.step("An administrator approves a standard account's UAC prompt; the helper acts for that account's role",
                       d.windows_standard_account_approved)
            d.step("Service lifecycle", d.lifecycle)
            d.step("Toolchain served from the runner's tool cache", d.toolchain)
            d.step("Removal unregisters and restores", d.remove_repo_runner)
        d.step("Organization runner", d.org_runner)
        d.step("JIT runner serves one job", d.jit)
    elif ok and args.suite == "recovery":
        if d.step("Update to another version and roll back", d.upgrades):
            d.step("Repair restores a deleted service", d.repair)
        d.step("An interrupted setup resumes", d.resume)
        d.step("Adopt a runner set up by hand", d.adopt)
    elif ok and args.suite == "shared":
        if d.step("Two runners share a restricted user, folder and rootless Docker", d.shared):
            d.step("SSH and SFTP are denied to the runner user", d.ssh_denied)
            if d.step("An unreadable peer journal stops removal; the encrypted backup restores it", d.journal_fails_closed):
                d.step("Removing one runner keeps what the other needs; the last restores everything", d.shared_removal)
    elif ok and args.suite == "operations":
        if d.step("A runner for the operations", d.ops_runner):
            d.step("Roles: an operator controls, cannot grant itself more, a viewer changes nothing; all audited", d.roles)
            d.step("The audit trail detects an edited entry", d.audit_tamper)
            d.step("Rotating the account database key keeps the account working", d.key_rotation)
            if d.step("Reconfigure grants a folder in place; clone copies the settings", d.reconfigure_clone):
                d.step("Bulk stop and start; monitoring alerts on stopped runners only", d.bulk_and_monitor)
                d.step("Fleet: export plans unchanged; prune removes exactly the dropped runner", d.fleet)
                d.step("Reconfigure takes the folder back exactly; removal", d.ops_removal)
    elif ok and args.suite == "manager":
        if d.step("Manager: add a repository runner with the saved account; a job runs on it", d.manager_add):
            d.step("Manager: stop and start; a job runs again", d.manager_stop_start)
            d.step("Manager: remove from this computer and unregister on GitHub", d.manager_remove)
        d.step("Manager refuses scripts and root, leaves on Ctrl-C and Ctrl-D; CLI automation unchanged", d.manager_boundaries)
    elif ok:
        d.step("Folder grants, rootless Docker, outbound limit, exact restore", d.privileges)
    d.step("Cleanup", d.cleanup)
    summary = "\n".join(f"{status} {name} ({detail})" for name, status, detail in d.results)
    d.note("\n== Summary\n" + summary)
    (Path(args.evidence) / "summary.json").write_text(json.dumps(
        [{"step": n, "status": s, "detail": x} for n, s, x in d.results], indent=2) + "\n")
    if d.facts:
        (Path(args.evidence) / "build.json").write_text(json.dumps(d.facts, indent=2) + "\n")
    sys.exit(0 if all(s == "PASS" for _, s, _ in d.results) else 1)


if __name__ == "__main__":
    main()
