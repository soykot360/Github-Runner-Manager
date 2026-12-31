# 3. Add a runner

[User guide](README.md) › Add a runner

Setting up a runner creates a dedicated operating-system user, a work folder,
the runner program and its service, and registers it with GitHub. Your
computer asks you to approve this as an administrator once; nothing else of
the app runs as administrator.

## Before you start

1. **Pick the target**: a repository (`https://github.com/OWNER/REPO`) or an
   organization (`https://github.com/ORG`, shared by its repositories).
2. **Pick a credential**: a saved account ([step 2](2-connect-github.md)), or
   a registration token from GitHub. The token is on the target's runner page,
   valid for one hour:
   - repository: `https://github.com/OWNER/REPO/settings/actions/runners/new`
   - organization: `https://github.com/organizations/ORG/settings/actions/runners/new`

   Copy only the token after `--token` in GitHub's sample command.
3. **Check the computer**:

   ```sh
   ghrunner preflight --url https://github.com/OWNER/REPO
   ```

   Each line must say `"ok": true`: free disk space (10 GiB recommended), the
   work folder's disk, HTTPS to every GitHub host the runner needs, and the
   runner's libraries. In the Desktop: **Health and backup → Health → Preflight**.

## Choices you will make

| Choice | Default | Change it when |
| --- | --- | --- |
| **Name** | This computer's name | You run several runners here: each needs its own name |
| **Labels** | `self-hosted`, the OS, the architecture and, in the Desktop and `ghrunner manager`, the runner's name | Workflows should pick this runner by a label such as `gpu` or `deploy` |
| **Runner group** | The organization's default group | Organization runners that only some repositories may use |
| **Profile** | **Restricted**: the runner user can't log in, use SSH or SFTP, or gain root through sudo; its service runs in a sandbox | Choose **Standard** only for jobs that need rootful Docker or system-wide changes |
| **Run jobs as** | A new dedicated user `ghr-NAME` | Several runners should share one existing non-admin user (they then share its access and Docker). It can be [changed later](4-operate.md#change-the-user-of-a-runner) |
| **Work folder** | `/opt/github-runner-manager/work/NAME` | Builds need another disk; only with the Standard profile or an existing user |
| **Extra folders** | None | Jobs must read (or write) a folder outside the work folder, such as a dataset or a deploy target |
| **Docker** | Off | Jobs use `docker` or container actions. Rootless Docker runs as the runner user (Linux). Rootful Docker needs the Standard profile and is equivalent to administrator access; on Windows it is the only kind and serves `docker` commands in steps, as GitHub runs container jobs on Linux only |
| **Outbound limit** | Any port | Only DNS, HTTP and HTTPS ports, to any host (Linux, Windows), or [only the websites you list](4-operate.md#change-settings-in-place) (Linux, Restricted profile without Docker) |
| **Ephemeral** | Off | One job per registration, then the runner unregisters: a clean runner for every job |
| **Start at boot** | On | The runner should only run when you start it |
| **Automatic updates** | On | You want to choose when GitHub's runner version changes ([step 4](4-operate.md#change-the-runner-version)) |

## Desktop

1. Open **Runners** and choose **Add runner**. The runner goes on the computer
   chosen in the bar at the top, if you manage
   [other computers](4-operate.md#other-computers).
2. **Where it runs jobs**: choose **Use a saved account** and search for the
   repository or organization, or type its URL. Without an account, choose
   **Paste a registration token from GitHub**. Give the runner a name, or keep
   this computer's name, and choose **Next**.

   ![Add runner, step 1: where it runs jobs](images/add-runner-target.png)

3. **Check and set up** lists every change, including libraries to install.
   The recommended settings are already filled in, so most runners need
   nothing else. To change them, open one of the options and choose **Save
   options**; the list is made again. **Back** returns without a change:
   - **Labels and startup**: extra labels (they start with the runner's name), runner
     group, ephemeral, automatic updates and start at boot.
   - **User and work folder**: the profile and who runs the jobs: a new user, or
     one from the list of users that already run runners here. A user whose runners
     have another profile, outbound limit or rootful Docker can't be chosen. A new
     dedicated user with the Restricted profile always gets the default work
     folder.
   - **Folders, Docker, network and limits**: read or read/write access to folders,
     Docker, the outbound limit, variables for jobs such as a
     [proxy](4-operate.md#change-settings-in-place), and processor and memory limits.

   ![Add runner options: profile, runner user and work folder](images/add-runner-user.png)

   ![Add runner options: extra folders, Docker and outbound network](images/add-runner-access.png)

4. Without an account, paste the registration token. Choose **Set up runner**
   and approve the administrator prompt. The progress view shows each step.
   **Stop after this step** pauses safely. If a step fails, fix the cause it
   shows and choose **Retry**: finished steps are kept, and a token-based setup
   asks for a fresh registration token.

The runner appears in **Runners** with one status: **Ready** when it waits for
jobs.

![Runners on this computer: one status and the next action for each runner](images/runners.png)

## CLI

### Answer questions

Run `ghrunner runner add` with no flags in a terminal. It asks for each
choice above, hides the token as you type, shows the review, then asks for
administrator approval. `ghrunner manager` offers the same through menus.

### One command

Preview first with `--dry-run`: it shows every change and requests nothing.
Then run the same command with `--yes`.

```sh
# With the default saved account
ghrunner runner add --url https://github.com/OWNER/REPO --name build-01 --labels linux-build --dry-run
ghrunner runner add --url https://github.com/OWNER/REPO --name build-01 --labels linux-build --yes

# With a registration token copied from GitHub's page (typed hidden, never on the command line)
read -rsp 'Registration token: ' t; echo
printf '%s\n' "$t" | ghrunner runner add --url https://github.com/OWNER/REPO --registration-token-stdin --yes; unset t

# With a registration token from gh, no saved account
gh api -X POST repos/OWNER/REPO/actions/runners/registration-token --jq .token |
  ghrunner runner add --url https://github.com/OWNER/REPO --registration-token-stdin --yes

# An organization runner in a group, with rootless Docker and a read-only data folder
ghrunner runner add --url https://github.com/ORG --group builders --docker --read /srv/data --yes

# Rootful Docker (administrator-equivalent)
ghrunner runner add --url https://github.com/OWNER/REPO --profile standard --docker-rootful --yes

# A fresh runner for every job
ghrunner runner add --url https://github.com/OWNER/REPO --ephemeral --yes
```

For an organization token from `gh`, use
`orgs/ORG/actions/runners/registration-token`.

### If setup stops

| Exit code | Meaning | What to do |
| --- | --- | --- |
| 0 | Done | |
| 2 | The request was refused before anything changed (a wrong flag, a name in use, a user that is an administrator) | Fix the request and run it again |
| 3 | A step failed; every finished step is recorded | Fix the cause shown, then run **the same command** again: it continues at the failed step. A registration token may have expired: use a new one |
| 1 | Another error | Read the message; see [diagnostics](5-diagnostics.md) |

## Check that it works

```sh
ghrunner runner list              # "service": {"installed": true, "running": true, ...}
ghrunner runner list --github     # with a saved account: also GitHub's "status": "online"
```

In the Desktop, **Runners** shows the service **Running** and GitHub
**Online**. On GitHub, the target's **Settings → Actions → Runners** page
lists it as **Idle**.

## Use it in a workflow

Send a job to the runner with `runs-on` and its labels. A job runs on a
runner that has **all** the labels listed.

```yaml
name: Build
on: [push, workflow_dispatch]
jobs:
  build:
    runs-on: [self-hosted, linux, linux-build]
    steps:
      - uses: actions/checkout@v4
      - run: make test
```

Every runner has `self-hosted`, its OS (`linux`, `macos` or `windows`) and
its architecture (`x64` or `arm64`), plus the labels you add. Labels are not
case-sensitive. Push the workflow, or start it from the repository's
**Actions** tab, and watch the job run; **Jobs** in the runner's
details (or `ghrunner runner jobs OWNER/REPO NAME`) lists it afterwards.

A self-hosted runner runs any code a workflow sends it. For a public
repository, anyone who opens a pull request could reach it; use self-hosted
runners with private repositories, or require approval for workflows from
outside contributors.

## More ways to add runners

| Task | Desktop | CLI |
| --- | --- | --- |
| Add one to another computer | Choose it in the bar at the top ([other computers](4-operate.md#other-computers)) | `ssh` to it and run `ghrunner` there |
| Run several jobs at the same time | Open the runner → **Settings → Jobs at the same time** ([how it works](4-operate.md#run-several-jobs-at-the-same-time)) | `ghrunner runner scale NAME 4 --yes` |
| Copy a runner's settings to a new one | Open the runner → **Settings → Clone** | `ghrunner runner clone SOURCE --name NEW --yes` |
| Take over a runner set up by hand with `config.sh` | **Health and backup → Adopt a runner** | `ghrunner runner adopt FOLDER --yes` |
| A single-use registration for each job (just in time) | – | `ghrunner runner add --url URL --jit --yes`, then `ghrunner runner jit NAME` |
| Describe all runners of a computer in one file | **Tools and access → Fleet file** | `ghrunner fleet plan fleet.json`, `ghrunner fleet apply fleet.json` ([step 6](6-maintain.md#fleet-files)) |

Next: [operate runners](4-operate.md).
