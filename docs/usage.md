# Desktop and CLI guide

Build the programs using the [installation prerequisites](../README.md).
Launch the desktop as your normal user. In **Accounts**, add a GitHub Cloud
personal access token using the [authentication guide](authentication.md). The repository, organization and runner views use the
profile selected in the sidebar. Token permissions depend on the target scope.

In the CLI, use `ghrunner account add`, `ghrunner account list`, then
`ghrunner --account ID repos` or
`ghrunner --account ID runners repo OWNER/REPO`. Successful commands print JSON
where applicable and exit with code 0. An error is reported on standard error
with exit code 1. Run `ghrunner --help` or `ghrunner completion --help` for
command details and completion setup.

Select a runner by name in **Runners** to open its GitHub details. The CLI
equivalent is `ghrunner --account ID runner inspect repo OWNER/REPO RUNNER_ID`.
Use the numeric ID from the runner list. The details show GitHub status,
activity, and label types. GitHub also supplies the runner version and whether
it is ephemeral when those fields are available. Organization and enterprise
scopes require a token with access to the selected target.

Use **Runner packages** to download or prepare the verified upstream archive.
The CLI equivalents are `ghrunner runner package download DIRECTORY` and
`ghrunner runner package stage DIRECTORY`. Registration and management of the
operating-system service are planned work.

## Local administration and recovery

- Use `ghrunner database check` or **Check local database** to verify the
  encrypted database and its structure.
- Use **Back up profiles** or `ghrunner backup create profiles.grmbackup` to
  save encrypted metadata in an existing directory on a filesystem that
  supports hard links. Provide a unique passphrase through the masked prompt
  or redirect one line with `--passphrase-stdin`.
- Use **Restore profiles** or `ghrunner backup restore profiles.grmbackup` to
  import missing profiles. Restoration preserves existing identities and
  rejects conflicting vault entries. Reconnect an imported profile with
  **Rotate** or `ghrunner account rotate ID`. The token must belong to the
  original GitHub identity.
- On Linux, unlock the user's Secret Service collection before opening the
  application. The desktop and CLI use the same vault and local state.
- Treat staged runner working folders as ordinary files on the host. Protect
  them separately with OS access controls and disk encryption.

Use [Application updates](updates.md) to check, download and verify packages.
