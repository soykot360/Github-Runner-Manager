# Threat model

This document describes the development preview on a single workstation.

## Trust boundaries

```mermaid
flowchart LR
    Human["Regular OS user"] --> CLI["CLI"]
    Human --> WebView["Wails WebView"]
    WebView --> Backend["Local Desktop backend"]
    CLI --> AccountService["Shared account operations"]
    Backend --> AccountService
    AccountService --> Database["SQLCipher database"]
    AccountService --> Vault["OS credential vault"]
    AccountService --> GitHub["GitHub Cloud API"]
    CLI --> Download["Verified runner downloader"]
    Backend --> Download
    Download --> GitHubFiles["GitHub release storage"]
    Download --> Staging["Private staging directory"]
```

The Desktop and CLI run under the invoking OS user's authority. The app's
embedded UI and backend share that authority. GitHub controls remote access
according to the selected account token. The official runner archive and its
contents are external input.

| Threat | Preview control | Remaining exposure |
| --- | --- | --- |
| Copied local database | SQLCipher authenticates and encrypts its pages. The OS vault holds the key. | A compromised administrator, active user session or running process can access secrets. |
| Cross-account requests | The app resolves the selected profile to its vault credential and validates identity on token rotation. | Someone using the same unlocked OS account can act as that user. |
| Credential exfiltration in transit | HTTPS to the GitHub API, rejected redirects and redacted API and vault errors. | GitHub token permissions and the OS trust store determine exposure. |
| Substituted upstream runner | Pinned SHA-256 and byte length, restricted HTTPS redirect targets, bounded extraction and rooted file writes. | A reviewed update is needed when the upstream pin becomes obsolete. |
| Malicious job or runner process | The preview stages files without starting a service or executing jobs. | A manually started runner has its configured OS account's access. Keep workloads isolated from the manager and its credentials. |
| Stolen portable backup | Argon2id derives the backup key. AES-GCM authenticates and encrypts profile metadata. | Weak passphrases remain susceptible to offline guesses. The backup does not include vault credentials. |
| Substituted manager package | Production CI attaches GitHub build provenance to preview files. The installation guide pins verification to the repository, workflow and source commit. | Native signing trust is limited to the disclosed platform signatures. |
| Update installation misuse | The installer downloads into a private directory and accepts only bytes matching the signed manifest of a newer release. On Ubuntu the root process repeats the release verification and ignores proxy settings. | A process running as the same user can replace user-writable copies of the app without the updater. |

For stable acceptance, the daemon and privileged helper must enforce caller
identity and typed authorization at their native IPC boundaries. Runner
accounts need independent filesystem and credential access, and the service
must distinguish runner-controlled files from manager-controlled files.
Privileged lifecycle actions require evidence of caller authorization,
audit integrity and rollback behavior.

See [the security policy](../SECURITY.md) for private vulnerability reporting.
