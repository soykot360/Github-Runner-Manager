# Roadmap

## Available in the preview

- Set up, operate, update, repair, adopt, clone and remove runners for
  repositories and organizations on github.com, on Linux, macOS and Windows,
  with dedicated restricted users, folder permissions and rootless Docker.
- Manage the runners of other Linux and macOS computers from the Desktop over
  SSH, and install or update the app there.
- Toolchains, fleet files, roles, an audit trail, just-in-time runners and
  workflow runs from the CLI.
- Encrypted backups, and signed packages that update themselves on Ubuntu,
  macOS and Windows.

The [capability matrix](docs/runner-capabilities.md) has the details and limits.

## Before a stable release

1. Live acceptance on every supported platform. The earlier acceptance
   workflows were removed after 0.1.1-beta.2, and the release script refuses a
   stable version without them.
2. A live run of browser sign-in, which needs a registered OAuth App.

## Not planned

GitHub Enterprise, a permanently running privileged service (see the
[decision](docs/architecture.md#decision-one-shot-helper-and-a-plaintext-hash-chained-audit-trail)),
runners on cloud machines, and paid code signing or notarization.

See the [release policy](docs/release-policy.md) for acceptance criteria.
