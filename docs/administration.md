# Administrator guide

## Workstation prerequisites

Run the Desktop and CLI in the same regular user's session. Encrypted profile
metadata and vault entries belong to that user's desktop identity. On Ubuntu an
unlocked Secret Service collection must be running. Windows uses Credential
Manager. macOS uses the active user's Keychain. See [installation](installation.md)
for compatible packages and verification steps. On a server without a
desktop session, add runners with registration tokens instead; they need no
vault.

Scope a github.com token to the resources you manage. With fine-grained tokens,
repository runners need repository Administration permission and organization
runners need organization Self-hosted runners permission: read to list them,
write to add, remove or relabel them. See [authentication](authentication.md). Enterprise-level runners and GitHub Enterprise Server aren't supported;
see [migration](migration.md#from-versions-that-managed-github-enterprise). [GitHub self-hosted runner REST API](https://docs.github.com/en/rest/actions/self-hosted-runners)

Use a saved account ID for automation and send secrets through the prompt or
redirected standard input. Token rotation verifies the original GitHub
identity. Removing a profile deletes its local token. Revoke the old token
in GitHub when it should cease to authenticate.

## Encrypted state and recovery

| Platform | Profile directory |
| --- | --- |
| Linux | `$XDG_CONFIG_HOME/GitHubRunnerManager`, with `~/.config` as the default config root |
| Windows | `%LOCALAPPDATA%\GitHubRunnerManager` |
| macOS | `~/Library/Application Support/GitHubRunnerManager` |

The profile directory contains the encrypted state database and process lock.
Do not move or copy a database while using the application. An existing
database requires its original key from the OS vault. The documented portable
backup exports profile metadata and encrypts it under a passphrase. Restore
metadata through the application and reconnect tokens per profile afterwards.
See [backups](guide/6-maintain.md#backups).

If you see an error about a locked vault, unlock the user's active session
vault and retry. If the database key is missing, preserve the state files
before attempting recovery from a portable backup. Use
`ghrunner database check` to check database integrity.

## Runners and who may change them

Setting up a runner creates its user, folders, service and access, after the
operating system authorizes it; removal undoes what setup created. See the
[user guide](guide/README.md). People manage the runners they set up;
administrators can give others a [role](guide/6-maintain.md#roles), and every
change is in the [audit trail](guide/6-maintain.md#audit-trail).

A job runs whatever code its workflow contains, as the runner user. Keep the
default restricted profile, use self-hosted runners with private repositories,
and use separate virtual machines for untrusted workflows. [GitHub self-hosted runner security](https://docs.github.com/en/actions/security-for-github-actions/security-guides/security-hardening-for-github-actions#hardening-for-self-hosted-runners)

`ghrunner runner package download` and `stage` fetch and verify GitHub's official
runner archive without setting up a runner, for inspection or offline use.

## Other computers

The Desktop manages other Linux, macOS and Windows computers through your own `ssh`. The
other computer needs the app, and root or `sudo` without a password to change
runners. [Other computers](guide/4-operate.md#other-computers) has a `sudoers`
rule limited to this app. Anyone who holds that SSH key can then change the
runners there: see the [threat model](threat-model.md).

## Build verification

CI artifacts have a short retention period. Use a successful `production`
push run and verify its digest, signer workflow, repository and commit as
described in [installation](installation.md). The development version identifies a
CI run. Protected release approval is required before publishing release packages. See the [release policy](release-policy.md).
