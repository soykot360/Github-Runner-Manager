# GitHub Runner Manager

Development preview of a cross-platform, local-first GitHub Actions runner administration platform. **Not production-ready.**

Implemented: Go CLI, OS/tool detection, GitHub Cloud account/repository/organization/runner read-only discovery, AES-256-GCM primitives (not persistent storage), native three-OS CI and Dependabot configuration.

Build: `go build ./cmd/ghrunner`
Test: `go test ./...`

Use `ghrunner --help` or `ghrunner doctor`. GitHub discovery requires an authorized token supplied via the environment as `GHRUNNER_TOKEN`; never put it into command arguments or repository files. This preview does not save credentials.

See [architecture and release gates](docs/architecture.md) and [security policy](SECURITY.md). Stable publication remains disabled.
