# Administer the development preview

## Workstation prerequisites

Run the Desktop and CLI in the same regular user's session. Encrypted profile
metadata and vault entries belong to that user's desktop identity. On Ubuntu an
unlocked Secret Service collection must be running. Windows uses Credential
Manager. macOS uses the active user's Keychain. See [installation](installation.md)
for compatible preview packages and verification steps.

Use a GitHub Cloud token scoped to the account and resources you intend to read.
Repository runner endpoints require repository Administration read permission
for fine-grained tokens. Organization runner endpoints require Self-hosted
runners read permission. Check the official permission table before creating a
token. Enterprise-level runners and GitHub Enterprise Server aren't supported;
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
See [backup and recovery commands](usage.md#local-administration-and-recovery).

If you see an error about a locked vault, unlock the user's active session
vault and retry. If the database key is missing, preserve the state files
before attempting recovery from a portable backup. Use
`ghrunner database check` to check database integrity.

## Runner packages

The **Runner packages** view and `ghrunner runner package stage` command
download and extract a pinned official runner. Keep the staging directory
within a user-controlled location. Runner provisioning, service management,
and workspace ACL configuration remain outside the preview. Use a disposable
host for running jobs and follow GitHub's account and repository access
guidance. A job can execute arbitrary workflow-provided code under its runner
identity. [GitHub self-hosted runner security](https://docs.github.com/en/actions/security-for-github-actions/security-guides/security-hardening-for-github-actions#hardening-for-self-hosted-runners)

## Build verification

CI artifacts have a short retention period. Use a successful `production`
push run and verify its digest, signer workflow, repository and commit as
described in [installation](installation.md). The preview version identifies a
CI run. Protected release approval and native runner acceptance are required
before publishing release packages. See the [release policy](release-policy.md).
