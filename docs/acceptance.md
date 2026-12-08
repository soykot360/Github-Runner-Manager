# Live acceptance

`.github/workflows/stable-acceptance.yml` proves a commit on real machines. It
installs the packages CI built for that exact commit (checksums and embedded
commit verified) the way [installation](installation.md) tells users to, then
uses only the CLI to set up runners, and real jobs to check them:

| Step | What must hold |
| --- | --- |
| GitHub App account | `account add-app` saves the App; its key goes to the OS vault and the key file is deleted |
| Repository runner | Setup through the privileged helper; the service runs and starts at boot; GitHub shows it online; a job runs as the dedicated account, which is not an administrator, cannot use sudo, list the manager's state or write system folders |
| Busy guard | `runner stop` is refused while a job runs, the service keeps running and the job succeeds |
| SSH denial (macOS) | SSH and SFTP with a valid key for the runner user are refused before a session starts, and `sshd -T` shows the manager's `DenyGroups` policy for that user |
| Standard account (Windows) | A new standard local account (Medium integrity) asks to stop the runner: Windows raises the real UAC credential prompt on the secure desktop; unanswered, it is cancelled, the CLI reports that authorization was cancelled and the runner keeps running |
| Approved UAC prompt (Windows) | A standard account asks to stop the runner and a throwaway administrator approves the real prompt (see below). The helper started through UAC serves that account over the named pipe, not the approver: without a role it refuses a runner the account does not own and the runner keeps running; with the operator role it stops it. The audit trail names the standard account for both; afterwards both accounts, their profiles, the password files and any helper or PsExec service are gone |
| Service lifecycle | stop, start, restart, disable and enable change exactly what they say; a job runs afterwards |
| Toolchain | `toolchain install node` puts Node in the runner's tool cache before the job starts, and `setup-node` uses it |
| Removal | The runner is gone locally and from GitHub |
| Organization runner | The same, registered for the organization |
| JIT runner | `runner jit NAME --jobs 1` registers a single-use runner, serves one job and exits; the registration is gone |

It runs on Ubuntu 26.04 (x64, ARM64), Windows Server 2025, Windows 11 ARM64,
macOS 26 (Apple Silicon, Intel) and Fedora 45 (x64, ARM64). GitHub has no
Fedora machines, so `.github/acceptance/fedora-host.sh` boots a disposable
Fedora 45 container running systemd on Ubuntu, installs the CLI RPM with `dnf`
and runs the same steps in it as an unprivileged user with sudo. Five more jobs
run on Ubuntu 26.04 x64; *Recovery and upgrades* also runs on macOS 26 (Apple
Silicon and Intel), Windows Server 2025, Windows 11 ARM64 and Fedora 45 x64:

| Job | What must hold |
| --- | --- |
| Recovery and upgrades | Update to another official runner version and roll back, GitHub reporting each version; `runner repair` restores a deleted service; a setup stopped after the package step finishes when the same command runs again; `runner adopt` takes over a runner configured by hand with `config.sh` (`config.cmd` on Windows) by the signed-in administrator, and runs it as a service under its own dedicated account: on Windows this proves the registration (its DPAPI machine-scope key) survives the change of service identity |
| Privilege and permissions | A job can read a `--read` folder but not write it, write a `--write` folder, cannot read an ungranted folder, runs rootless Docker with container root mapped to an unprivileged user, and reaches HTTPS but not SSH with `--outbound web`, from the job and from inside a rootless container; after removal every folder's ACL is exactly as before (including an entry another tool set) and no firewall table is left |
| Shared restricted user | Two runners run as one restricted user, one with write and one with read access to the same folder, both with rootless Docker and `--outbound web`; each job runs as that user with only its own access, cannot read an ungranted folder and cannot use sudo; SSH and SFTP with a valid key for the user are refused and sshd logs the manager's `DenyGroups` policy as the reason; an encrypted `backup runners` file does not reveal runner, user or folder names; with the peer's journal made unreadable, removing the other runner is refused and changes nothing, and after the damaged journal is set aside `backup restore-runners` brings it back; removing one runner leaves the user, folder access, Docker and policies the other's next job needs; removing the last restores every ACL exactly, deletes the user and leaves no SSH policy or firewall table |
| Roles, audit and fleet operations | `access grant` writes a sudoers rule that `visudo` accepts, for the operator and not the viewer; a second person with the operator role restarts a runner they did not set up (typing their own password at sudo's prompt) but cannot grant themselves a role; a viewer cannot stop it; the audit trail names both, `audit verify` passes, fails after one entry is edited and passes once it is restored; after `access revoke` the operator is refused; `backup rotate-key` keeps the account working; `runner reconfigure --read` grants a folder in place (proved by a job) and `--no-folders` restores its ACL exactly; `runner clone` gets its own user and the source's folders and runs a job; `runner bulk stop` stops both and `monitor --fail-on-alert` fails naming them, `bulk start --all` brings them back online with no alert; `fleet export` plans as unchanged, and dropping the clone with `prune` plans and applies exactly its removal: the service is gone and GitHub no longer lists it, while its user and workspace stay as with a plain `runner remove` |
| Interactive CLI Manager | `ghrunner manager` runs in a real pseudo-terminal (60 columns) and is answered as a person types: with the saved App account it adds a repository runner through the Add a runner questions and its review, a job runs on it as the runner user; from Runners on this computer it stops and starts the runner (the service state follows each step) and another job runs; *Remove from this computer* unregisters it and deletes the work folder and user setup created, and neither `runner list` nor GitHub lists it afterwards. Without a terminal `ghrunner manager` exits 2, under `sudo` it refuses to run, Ctrl-C at a menu exits 130 and Ctrl-D leaves cleanly; `runner list` still prints JSON and `runner add --dry-run` still prints its review without asking |

## Desktop click-through

*Desktop click-through* runs on the same six desktop platforms (Ubuntu x64 and
ARM64, Windows x64 and ARM64, macOS Apple Silicon and Intel). It installs the
Desktop package of the commit (the `.deb`, the app from the `.dmg`, or the
Windows installer), records the SHA-256 of the installed `ghrunner-desktop`
and `ghrunner` executables in `build.json`, and drives the app through the
platform's accessibility API (AT-SPI, AX, UI Automation) by role and visible
name, as a screen reader user would. Every change goes through the app and its
native backend:

| Step | What must hold |
| --- | --- |
| The app opens | The window shows the version of this build |
| Add runner with a registration token | Onboarding's token path: URL, name, labels, a read-only folder; setup finishes through administrator authorization; the service runs and starts at boot; a job runs as the new user, can read the granted folder but not write it, and cannot read an ungranted one |
| Status and service controls | Stop, Start, Restart, Don't start at boot and Start at boot from the row's Actions menu change exactly that, the table says so, and a job runs afterwards |
| Logs and security controls | The Logs dialog shows runner diagnostics and nothing shaped like a token; Security controls opens for the runner |
| Change the runner version and roll back | Switch to another official version and roll back from the menu; GitHub reports each version; a job runs |
| Remove with a removal token | Remove, with a pasted removal token, the work folder and the user: gone locally and from GitHub, the user deleted, both folders' ACLs exactly as before |
| Add runner with a saved account | Opened from Runners on GitHub → Add runner. A GitHub App account saved with the CLI (the app reads the same profile store) is preselected; setup and a job; Remove… with *Also remove it from GitHub* cleared removes it locally and leaves it registered; Runners on GitHub → the runner → Delete on GitHub removes the registration |

Administrator authorization is the platform's own: on Linux the app runs
`pkexec`, which a polkit rule approves for the test account, as an
administrator approving the prompt would; on Apple Silicon macOS the app's
`osascript` request opens the SecurityAgent dialog, into which the job types a
throwaway administrator's name and password; on the Intel macOS image that
dialog is closed to accessibility (AX error -25204), so the job sets
`system.privilege.admin` to allow for the run and restores it, as the polkit
rule does on Linux (`build.json` records which way each run approved);
GitHub-hosted Windows sessions are
already elevated, so the app runs the helper in-process there (see the
standard-account step above for the prompt itself). Browser tests with a
mocked backend (`desktop/ui/tests`) and CI's launch smoke test of each
native build are separate evidence and are not counted here.

The outbound limit filters ports (DNS, HTTP, HTTPS), not hosts: an
unapproved HTTPS destination is reachable by design, so no destination
allowlist is claimed or tested. A firewall cannot enforce one reliably: the
hosts a runner needs are names (`*.actions.githubusercontent.com`,
`*.blob.core.windows.net` for caches and artifacts, package registries) behind
CDNs whose addresses change between lookups, and some are wildcards that
resolve to nothing a rule could list. Addresses resolved at setup would block
the runner itself when they rotate. Allowlisting destinations needs a filtering
proxy in front of the runner, which the manager does not provide (see
[limit 8](runner-capabilities.md)). The privilege and shared jobs install `docker-ce-rootless-extras` from Docker's signed
apt repository, as [runner capabilities](runner-capabilities.md) asks of users.

On macOS and Linux the CLI runs in a terminal and authorizes with `sudo`, as a
person would. GitHub-hosted Windows sessions are elevated administrators
(`ConsentPromptBehaviorAdmin` 0), so their own requests never prompt; from a
standard account UAC asks for credentials on the secure desktop. Only a program
running as SYSTEM on that desktop can reach the prompt, so the operator who
approves it is automated: `.github/scripts/uac_approver.py`, started with
Sysinternals PsExec (`-s -x`, Authenticode signature checked as Microsoft's),
finds the prompt through UI Automation, checks that it offers the throwaway
administrator the test created, enters that account's random password from a
file only SYSTEM and Administrators can read, and presses Yes. Nothing else
about the path is changed: the prompt, the credential check, the elevated
helper, the pipe and the role checks are Windows' and the product's own. It
runs on Windows Server 2025 and Windows 11 ARM64.

## Setup

1. A test organization and a private test repository with
   [`.github/acceptance/probe.yml`](../.github/acceptance/probe.yml) as
   `.github/workflows/probe.yml`. Runners there are created and removed by the
   tests.
2. A private GitHub App owned by that organization with Administration,
   Actions and Organization self-hosted runners (write), Contents and Metadata
   (read), installed on the test repository only.
3. An `acceptance` environment in this repository, deployable from
   `production` and `acceptance/*` only, with the secrets `ACCEPTANCE_APP_ID`,
   `ACCEPTANCE_APP_KEY` and `ACCEPTANCE_INSTALLATION_ID`. Pull requests from
   forks never receive them.

Run it by pushing the commit to an `acceptance/…` branch after CI passed for
it, or with **Run workflow** on `production`. The log is the evidence; it never
contains a token or key (the transcript is filtered and Actions masks secrets).

## Not yet covered

Enterprise-level runners and GitHub Enterprise Server are no longer supported,
so there is no Enterprise acceptance job. Every job `release.py stable_jobs`
lists must succeed in the acceptance run for the exact commit; a missing,
skipped, cancelled or failed one blocks a stable release
(`test_a_missing_or_failed_acceptance_job_blocks_stable`).

- The OAuth device flow needs a registered OAuth App with device flow enabled
  (its client ID built in or in `GHRUNNER_OAUTH_CLIENT_ID`) and a person to
  enter the code in a browser. Completion, cancellation, an expired code, the
  account saved and the credential cleanup are tested against a fake GitHub
  only.
- Repair, resume and adopt (*Recovery and upgrades*) run live on Ubuntu,
  macOS on Apple Silicon and Intel, Windows Server 2025, Windows 11 ARM64 and
  Fedora 45 (x64, in the systemd container). Version change and rollback,
  folder grants and their exact restore also run on every desktop platform
  through the Desktop click-through.
