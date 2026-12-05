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
| Service lifecycle | stop, start, restart, disable and enable change exactly what they say; a job runs afterwards |
| Toolchain | `toolchain install node` puts Node in the runner's tool cache before the job starts, and `setup-node` uses it |
| Removal | The runner is gone locally and from GitHub |
| Organization runner | The same, registered for the organization |
| JIT runner | `runner jit NAME --jobs 1` registers a single-use runner, serves one job and exits; the registration is gone |

It runs on Ubuntu 26.04 (x64, ARM64), Windows Server 2025, Windows 11 ARM64,
macOS 26 (Apple Silicon, Intel) and Fedora 45 (x64, ARM64). GitHub has no
Fedora machines, so `.github/acceptance/fedora-host.sh` boots a disposable
Fedora 45 container running systemd on Ubuntu, installs the CLI RPM with `dnf`
and runs the same steps in it as an unprivileged user with sudo. Two more jobs
run on Ubuntu 26.04 x64:

| Job | What must hold |
| --- | --- |
| Recovery and upgrades | Update to another official runner version and roll back, GitHub reporting each version; `runner repair` restores a deleted service; a setup stopped after the package step finishes when the same command runs again; `runner adopt` takes over a runner configured by hand with `config.sh` |
| Privilege and permissions | A job can read a `--read` folder but not write it, write a `--write` folder, cannot read an ungranted folder, runs rootless Docker with container root mapped to an unprivileged user, and reaches HTTPS but not SSH with `--outbound web`; after removal every folder's ACL is exactly as before (including an entry another tool set) and no firewall table is left |

The privilege job installs `docker-ce-rootless-extras` from Docker's signed
apt repository, as [runner capabilities](runner-capabilities.md) asks of users.

On macOS and Linux the CLI runs in a
terminal and authorizes with `sudo`, as a person would; GitHub-hosted Windows
machines run it elevated, so the UAC prompt and the helper pipe are not part
of this run (the Windows host test in CI covers the runner account itself).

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

A stable release also requires *Enterprise acceptance* (`release.py`):
enterprise runners and GitHub Enterprise Server, which need an enterprise
account. That job does not exist yet, so stable releases stay blocked. Recovery and privilege checks run on Linux only;
macOS and Windows have unit and host tests for them, not live ones.
