# User guide

GitHub Runner Manager sets up and runs GitHub Actions **self-hosted runners**
on your own Linux, macOS and Windows computers, for repositories and
organizations on github.com. This guide takes you from installation to a
working runner, then through daily operation, health checks, maintenance and
removal. Each task shows the **Desktop app** and the **command line** side by
side, so you can follow it with whichever you have.

## Pick your tool

All three share the same accounts and records. The Desktop covers everyday
work, here and on [other computers over SSH](4-operate.md#other-computers); the terminal manager and
CLI also have toolchains, fleet files, workflow runs, roles, the audit trail,
runner groups and just-in-time runners.

| | Desktop app | Terminal manager | CLI |
| --- | --- | --- | --- |
| Start it with | the app menu, Start menu or Applications | `ghrunner manager` | `ghrunner COMMAND` |
| Best for | a computer with a screen | a server over `ssh -t`: menus, no commands to remember | scripts, automation, copy-paste |
| Installs with | the Desktop package | the CLI package | the CLI package |

The terminal manager is a keyboard menu: type a number to choose, `/text` to
search, `b` to go back and `q` to quit. In a question, Enter keeps the
default, `:b` goes back a step and `:c` cancels. Every change shows a review
first.

## Steps

1. [Install](1-install.md): download, verify, install and check the app.
2. [Connect GitHub](2-connect-github.md): save an account, or skip it and use
   a one-hour registration token.
3. [Add a runner](3-add-runner.md): set one up and use it in a workflow.
4. [Operate runners](4-operate.md): status, logs, start, stop, labels,
   settings, versions and your other computers.
5. [Health check and diagnostics](5-diagnostics.md): a checkup routine, and
   what to do when something is wrong.
6. [Maintain](6-maintain.md): app updates, toolchains, backups, roles, the
   audit trail, fleet files and workflow runs.
7. [Remove and uninstall](7-remove.md): remove runners, accounts and the app.

[CLI reference](cli-reference.md) lists every command and flag.
[Troubleshooting](../troubleshooting.md) maps error messages to fixes.

## Quick start

**Desktop:** install the app ([step 1](1-install.md)), open it as your normal
user, choose **Add runner with a token** on the **Runners** page, enter a
repository URL and choose **Next**. Check what setup will do, paste the token
from GitHub and choose **Set up runner**. Your computer asks for administrator approval once.

![First run: add a runner with a token or connect a GitHub account](images/runners-onboarding.png)

Closing the window keeps the app running. Its icon is in the menu bar on macOS,
the notification area on Windows and the top bar on Linux: open the window or
choose **Quit** from there. Linux desktops without such icons, such as Fedora's
GNOME without the AppIndicator extension, quit the app when the window closes.
Runners are system services and keep working either way.

**Linux server, no desktop:** install the CLI package ([step 1](1-install.md)),
then:

```sh
ghrunner version                                         # the app runs
ghrunner preflight --url https://github.com/OWNER/REPO   # disk, network, libraries
ghrunner runner add --url https://github.com/OWNER/REPO  # asks for the token and settings
ghrunner runner list                                     # the runner and its service
```

`runner add` asks for the registration token with hidden input. Get it from
the repository's **Settings → Actions → Runners → New self-hosted runner**
page; it is valid for one hour. The runner then shows as **Idle** on that
GitHub page, and jobs with `runs-on: self-hosted` run on it.

## Words used in this guide

| Word | Meaning |
| --- | --- |
| Runner | GitHub's program that takes jobs from a repository or organization and runs them on this computer, as a service |
| Target | The repository (`https://github.com/OWNER/REPO`) or organization (`https://github.com/ORG`) a runner serves |
| Account | A saved GitHub sign-in (GitHub CLI session, token or GitHub App). Its secret stays in the operating system's vault: Keychain, Credential Manager or Secret Service |
| Registration token | A one-hour token from GitHub's *New self-hosted runner* page. It only lets one runner join the target; no account is saved |
| Runner user | The operating-system user jobs run as. By default a new dedicated user `ghr-NAME` that cannot log in |
| Profile | **Restricted** (default: no login, SSH or sudo for the runner user, sandboxed service, rootless Docker only) or **Standard** (none of these limits) |
| Work folder | Where jobs check out and build code: `/opt/github-runner-manager/work/NAME` by default |
| Journal | The manager's record of each runner's setup. A setup that stops partway resumes from it when you run the same command again |
| Helper | The same program, started with administrator rights for one change after your OS asks you to approve it. Nothing else runs as administrator |

## Where things are kept

| What | Linux and macOS | Windows |
| --- | --- | --- |
| Runner program and registration | `/opt/github-runner-manager/runners/NAME` | `C:\ProgramData\github-runner-manager\runners\NAME` |
| Work folders | `/opt/github-runner-manager/work/NAME` | `C:\ProgramData\github-runner-manager\work\NAME` |
| Home folders of runner users setup created | `/opt/github-runner-manager/home/USER` | Windows keeps the user's profile itself |
| Setup records and the audit trail | `/opt/github-runner-manager/state` | `C:\ProgramData\github-runner-manager\state` |
| Toolchains shared by runners | `/opt/github-runner-manager/toolcache` | `C:\ProgramData\github-runner-manager\toolcache` |
| One shared copy of each runner version (Linux) | `/opt/github-runner-manager/packages` | |
| Your saved accounts (encrypted database) | Linux: `~/.config/GitHubRunnerManager`; macOS: `~/Library/Application Support/GitHubRunnerManager` | `%LOCALAPPDATA%\GitHubRunnerManager` |
| Account secrets and the database key | Secret Service (Linux), Keychain (macOS) | Credential Manager |

Nothing is kept in your home folder except your own saved accounts and the
app's preferences, such as the theme, the language, the update channel and the list of your
other computers.
