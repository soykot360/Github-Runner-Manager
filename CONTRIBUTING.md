# Contributing

Open an issue to discuss changes to runner execution, local privileges or data
formats. Keep pull requests focused and use Conventional Commit titles such as
`fix: reject invalid runner archives`.

Run the [development checks](docs/development.md) before requesting review, and
update the [user guide](docs/guide/README.md) when what people see changes. Use
disposable native environments for tests that affect users, permissions, or
services. Public pull requests must be safe to run on GitHub-hosted machines.

Open pull requests against `production` from a short-lived branch.

The maintainer, [@soykot360](https://github.com/soykot360), reviews and merges
changes. Use [private security reporting](SECURITY.md) for vulnerabilities.

To run the tracked-file check before commits, set
`git config core.hooksPath .githooks`. The hook also runs a staged secret
scan when Gitleaks is installed. CI runs both checks on the merged tree.
