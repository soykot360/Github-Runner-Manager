# Threat model

This document describes the app on one computer, and on the other computers
it manages over SSH.

## Trust boundaries

```mermaid
flowchart LR
    Human["Regular OS user"] --> CLI["CLI"]
    Human --> WebView["Desktop interface in the system WebView"]
    WebView --> Backend["Local Desktop backend"]
    CLI --> AccountService["Shared account operations"]
    Backend --> AccountService
    AccountService --> Database["SQLCipher database"]
    AccountService --> Vault["OS credential vault"]
    AccountService --> GitHub["GitHub Cloud API"]
    CLI --> Download["Verified runner downloader"]
    Backend --> Download
    CLI --> Helper["Privileged helper"]
    Backend --> Helper
    Helper --> Runners["Runner services, one OS user each"]
    Backend -->|"system ssh"| Other["ghrunner on another computer"]
    Download --> GitHubFiles["GitHub release storage"]
    Download --> Staging["Private staging directory"]
```

The Desktop and CLI run under the invoking OS user's authority. The app's
embedded UI and backend share that authority. GitHub controls remote access
according to the selected account token. The official runner archive and its
contents are external input.

| Threat | Control | Remaining exposure |
| --- | --- | --- |
| Copied local database | SQLCipher authenticates and encrypts its pages. The OS vault holds the key. | A compromised administrator, active user session or running process can access secrets. |
| Cross-account requests | The app resolves the selected profile to its vault credential and validates identity on token rotation. | Someone using the same unlocked OS account can act as that user. |
| Credential exfiltration in transit | HTTPS to the GitHub API, rejected redirects and redacted API and vault errors. | GitHub token permissions and the OS trust store determine exposure. |
| Substituted upstream runner | Pinned SHA-256 and byte length, restricted HTTPS redirect targets, bounded extraction and rooted file writes. | A reviewed update is needed when the upstream pin becomes obsolete. |
| Malicious job or runner process | Jobs run as a dedicated non-admin user (or a chosen non-admin user; administrators and the manager's own account are refused). Its files and work folder are private to it. Extra folders are granted by ACL only after resolving links, never for the home folder itself, credential folders (`.ssh`, `.gnupg`, `.config`, `Library`, `.docker`, cloud CLIs), system locations or other users' data. Setup verifies the runner user can reach its grants and cannot list the manager user's home. Runner journals are not readable by runner users. | Granted folders and any Docker access are the job's to use. Rootful Docker access is administrator-equivalent and needs explicit consent. A job can read its own runner's registration file. |
| Runner user escaping its role | Restricted profile (default): no login shell, locked password, SSH and SFTP denied through an sshd drop-in, sudo rules refused and blocked by `NoNewPrivileges`; the service runs read-only on system folders with a private /tmp, other homes and the manager's state hidden. Each control is checked against the live system and shown. Rootless Docker gives jobs containers without a root daemon. | Anything the user itself can reach stays reachable to every runner sharing it. Rootless containers run outside the service sandbox. The port limit filters ports, not hosts. The website limit (Linux, Restricted profile) also hides the services that look up names for others, and checks the name a program asks the proxy for, not what is sent there: a listed website that others can write to, and GitHub's own `*.blob.core.windows.net`, can still take data out. Kernel exploits are out of scope; use separate virtual machines for untrusted workflows. |
| Shared users and pre-existing permissions | Shared resources are reference-checked from the runner journals under a host lock; prior ACL entries and masks are journaled before the first change and restored exactly; grants that would widen a masked entry are refused. | Between the snapshot and `setfacl`, another administrator changing the same ACL can race the manager. |
| Privileged helper misuse | The helper runs only after OS authorization, from an executable that only root (on macOS, also the person asking) can replace, for the user who owns the private request socket, and verifies peer IDs from the kernel. It accepts one bounded, versioned request (1 MiB, 30 s deadline) without shell text or free paths, acts only on a root-only journal, checks runner ownership, and never runs a shell. Root never follows paths inside folders runner jobs control. | Anyone who can authorize as an administrator can run any helper operation, as they could with `sudo`. On macOS, an app copied into place by drag and drop belongs to the signed-in user, so other code running as that user could replace it before the next prompt; install it as an administrator-owned app to close that gap. The same applies to the default per-user Windows install under `%LOCALAPPDATA%\\Programs`. |
| Toolchain downloads | Only publisher hosts, also after redirects; HTTPS; nothing is installed without a matching publisher digest and size; archives are unpacked through os.Root, links must stay inside the tree and nothing is group- or world-writable; the shared store is root-owned and read-only; runner tool caches are changed only as the runner user. | Trust rests on each publisher's HTTPS index and digest, not on a signature this app checks (Node.js GPG, Microsoft Authenticode and Apple notarization are not verified). Python's ensurepip runs as root once, from the verified build, before the copy is made read-only. A runner user can replace its own links; that changes only its own jobs. |
| Managing another computer over SSH | The app runs the installed `ghrunner remote` through the system's own `ssh`, with host key checking and no agent, X11 or port forwarding. The address is checked so `ssh` can't read it as an option, and the remote command is constant. The other end answers a fixed list of typed operations, then exits; nothing listens there. GitHub accounts are never sent, only one registration or removal token for one step. | The other computer is trusted: it reports which repository a runner belongs to, and a token for that repository is sent to it on removal. Allowing `sudo` without a password lets anyone with that SSH key change its runners. |
| Alerts to a webhook or mailbox | The webhook address and mail password are in the operating system vault, never shown again and left out of errors. Only `https://` and encrypted SMTP are used, redirects are not followed, and a saved password goes only to the server and user it was given for. | A message names the computer, the runner and the problem; the chosen service and its members can read that. |
| JIT supervision | The account token is sent to the helper over its private connection and kept only in its memory for the run; each job gets a single-use registration whose files exist only while that job's service runs, readable only by the runner user. | The helper process holds the token for the whole run, as root. An App installation token expires after an hour and the run ends with it. A job's processes left behind after the service stops are ended by the service manager, not by the supervisor. |
| Cleaning a work folder and writing job variables as root | Both work inside folders the runner user controls. Links are deleted, never followed, and the folder is opened once and must be the runner user's own; `.env` is read only if it is a regular file with a single name, and replaced by a new file. Names the runner sets itself, line breaks and control characters are refused. | Variables are readable by every job and saved in plain text; they are not for secrets. |
| Scheduled cleaning and backups as root | The system starts a copy of the program in the manager's own folder, which only administrators can change; the installed app may belong to a person. The command takes no input: what is due is read from root-owned files. The backup folder is opened once without following links, only new files are made in it, and only files with this computer's own names are deleted. | The backup passphrase is stored in plain text, readable by root only, like the runner state it protects. Whoever owns the backup folder can delete the backups. |
| Undetected or denied changes | Every helper change and refusal is appended to a root-only, hash-chained audit trail; `ghrunner audit verify` reports edits, gaps and reordering. Roles narrow who may act on other people's runners; the helper enforces them. | An administrator can rewrite the whole chain consistently; keep the head hash from `audit verify` elsewhere to detect that. Entries are not encrypted: they hold no secrets, and a key root holds would not stop root. An operator or auditor sudo rule lets that group run the helper as root, so a helper bug would be reachable by them. |
| Windows runner account | A local account with a random password replaced each time the manager acts as it and never stored; every sign-in except as a service is denied; setup steps run as that account through `CreateProcessWithTokenW`, never elevated, because its folder is its own. The helper accepts only the process UAC started (pipe client process ID) and acts for the account that created the pipe. | Administrators can reset the password or read the service configuration, as with any service account. Windows Firewall rules apply only while a firewall profile is on. |
| Runner token exposure | Registration and removal tokens are requested or pasted only at the last step, held in memory, passed over the helper socket and to `config.sh` through upstream's protected environment input, and redacted from errors and logs. | During `config.sh` (seconds), root and the runner user can read its environment. A pasted token stays valid on GitHub for up to an hour. |
| Stolen portable backup | Argon2id derives the backup key. AES-GCM authenticates and encrypts profile metadata. | Weak passphrases remain susceptible to offline guesses. The backup does not include vault credentials. |
| Installing the app on another computer | Offered only when the computer answers that the app is missing, and done after consent. The DEB of this exact version is verified here against the signed release, sent over SSH and compared with the verified SHA-256 there before APT runs. On Windows the installer is checked the same way before it runs. The program sent is fixed; the checksum is the only value placed in it. | It needs root or `sudo` without a password on that computer; the Windows installer has no trusted Authenticode signature and relies on this check. |
| Reading the SSH configuration | The import reads host names from `~/.ssh/config` only when asked, never keys, and shows them for you to pick. | Aliases in that file are trusted as the user's own. |
| Substituted manager package | Production CI attaches GitHub build provenance to its files. The installation guide pins verification to the repository, workflow and source commit. | Native signing trust is limited to the disclosed platform signatures. |
| Update installation misuse | The installer downloads into a private directory and accepts only bytes matching the signed manifest of a newer release. On Ubuntu the root process repeats the release verification and ignores proxy settings. | A process running as the same user can replace user-writable copies of the app without the updater. |

The privileged helper is described in
[architecture](architecture.md#privileged-runner-helper). The
[roadmap](../ROADMAP.md) names the platforms where the Rust version still has
to run real jobs.

See [the security policy](../SECURITY.md) for private vulnerability reporting.
