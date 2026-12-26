# 2. Connect GitHub

[User guide](README.md) › Connect GitHub

The app works with repositories and organizations on github.com. You can
work with or without a saved account:

| | Registration token, no account | Saved account |
| --- | --- | --- |
| Add a runner | Yes: paste a one-hour token from GitHub | Yes: the app requests the token itself |
| Remove it from GitHub | With a one-hour removal token | Yes |
| See runners, repositories, organizations, groups, jobs | No | Yes |
| Change labels and groups, run workflows, fleet files, monitor GitHub state | No | Yes |
| Needs | Nothing | An unlocked OS vault ([servers](1-install.md#linux-the-account-vault)) |

To only add runners, skip to [add a runner](3-add-runner.md) and choose the
token. Connect an account to manage runners from here as well.

## Choose a sign-in method

| Method | Use when | What is saved |
| --- | --- | --- |
| **GitHub CLI session** | You already use `gh` and ran `gh auth login` | Nothing: the app asks `gh` for the token when it needs one |
| **Personal access token** | No `gh`, or a separate token for this computer | The token, in the OS vault |
| **GitHub App** | An organization wants a bot identity and short-lived tokens | The App's private key, in the OS vault |
| **Browser sign-in** | Only shown when the build has an OAuth App configured | The OAuth token, in the OS vault |

### Permissions the account needs

| To | Fine-grained token or GitHub App | Classic token |
| --- | --- | --- |
| Add, remove and relabel **repository** runners | Repository **Administration: Read and write** | `repo` |
| Add, remove and relabel **organization** runners, manage runner groups | Organization **Self-hosted runners: Read and write** | `admin:org` |
| List and re-run workflow runs, see a runner's jobs | Repository **Actions: Read** (**Read and write** to dispatch, cancel or re-run) | `repo` |
| List repositories | Repository **Metadata: Read** (always included) | none extra |

You must also be an administrator of the repository, or an owner of the
organization. For the full list, see [authentication](../authentication.md).

To create a fine-grained token: **GitHub → Settings → Developer settings →
Personal access tokens → Fine-grained tokens → Generate new token**
([open](https://github.com/settings/personal-access-tokens/new)). Pick the
resource owner, select the repositories, set the permissions above and an
expiry, then copy the token once.

## Desktop

1. Open **Accounts** (under **Settings**) and choose **Connect GitHub account**.
2. Pick a method (**Sign in with GitHub in your browser** appears only in builds configured for it):
   - **Use a GitHub CLI session**: choose the login shown. If it is missing, run
     `gh auth login` in a terminal, then **Refresh GitHub CLI sessions**.
   - **Use a personal access token**: paste the token, choose **Validate
     connection and access**, read the results, then save. **Copy
     permission checklist** gives you the list above.

     ![Personal access token: permission guide, token and validation](images/accounts-token.png)

   - **Use a GitHub App**: enter the App ID, choose its `.pem` key file, then
     **Find installations** and pick one.
3. The account appears in **Saved accounts**. The account in the bar at the
   top of the window is the **current** one: every GitHub action uses it.
   Choose **Use** on another row to switch. Accounts stay on this computer,
   also while you manage [another one](4-operate.md#other-computers).

![Connect GitHub account: browser, GitHub CLI session, personal access token or GitHub App](images/accounts-connect.png)

**Check sign-ins** tests every saved account and shows in its row whether it still
works; **Sign in again…** there renews one that doesn't.

Each account's **Actions** menu has:

| Action | What it does |
| --- | --- |
| **Verify identity** | Checks the credential still works and shows who it acts as |
| **Check access** | Probes a repository or organization: visibility, runner list and groups, read-only |
| **Rename** | Changes the name shown in this app only |
| **Set as default** / **Clear default** | The default account is preselected when the app starts and used by the CLI without `--account` |
| **Replace token** / **Replace key** | Saves a new token (it must belong to the same GitHub user) or a new App key. A GitHub CLI session has neither: run `gh auth refresh` |
| **Remove** | Deletes the saved account and its secret from this computer. Revoke the token on GitHub yourself |

![An account's Actions menu, and the local account data tools](images/accounts-menu.png)

## CLI

The guided way: `ghrunner setup` checks the encrypted storage and walks you
through connecting the first account.

Step by step:

```sh
# GitHub CLI session
ghrunner account gh-sessions              # logins gh is signed in to
ghrunner account connect-gh LOGIN

# Personal access token: asked with hidden input, or piped
ghrunner account add
gh auth token | ghrunner account add --token-stdin

# GitHub App
ghrunner account app-installations --app-id 123456 --key-file app.pem
ghrunner account add-app --app-id 123456 --key-file app.pem --installation 7890

ghrunner account list                     # IDs, names, default
ghrunner account default ID               # used when --account is not given
ghrunner account verify                   # who the default account acts as
ghrunner --account ID account check-access repo OWNER REPO
ghrunner --account ID account check-access org ORG
```

Never pass a token as a command argument: other users can see arguments in
the process list. Use the prompt or `--token-stdin`.

Maintenance:

```sh
ghrunner account rename ID "Build bot"
ghrunner account rotate ID                # new token, same GitHub user
ghrunner account rotate-app-key ID --key-file new.pem
ghrunner account remove ID                # also deletes the secret; revoke the token on GitHub
```

## Look around GitHub

With an account connected, you can list what it can see:

| Desktop page | CLI |
| --- | --- |
| The target list in **Runners on GitHub** and **Add runner** | `ghrunner repos`, `ghrunner orgs` |
| **Runners on GitHub**: pick a repository or organization; select a runner for its details | `ghrunner runners repo OWNER/REPO`, `ghrunner runners org ORG`, `ghrunner runner inspect repo OWNER/REPO RUNNER_ID` |
| – | `ghrunner groups list org ORG` |

![Runners on GitHub for one repository](images/github-runners.png)

If a repository is missing from a list, type it with **Enter target
manually** (Desktop) or pass it on the command line: GitHub hides resources
the account cannot read.

Next: [add a runner](3-add-runner.md).
