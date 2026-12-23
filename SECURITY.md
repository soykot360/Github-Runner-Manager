# Security policy

This development preview is intended for evaluation with a regular operating
system user. Fixes ship in the newest prerelease; update before reporting. Use disposable VMs for untrusted runner workloads. Access to a
rootful Docker socket grants administrator-equivalent control over the host.

Report vulnerabilities through
[GitHub private vulnerability reporting](https://github.com/soykot360/Github-Runner-Manager/security/advisories/new).
The [threat model](docs/threat-model.md) describes the trust boundaries and known
limits. Exclude tokens, private keys and unredacted logs from public issues.

Production release requirements are in the [release policy](docs/release-policy.md).
