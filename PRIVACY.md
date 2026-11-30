# Privacy

The application stores profile identifiers and GitHub logins in a local
SQLCipher database. GitHub tokens and the database key are stored in the
active user's operating-system credential vault. A portable profile backup
encrypts profile metadata with the chosen passphrase. Tokens and the database
key stay in the vault.

GitHub account and inventory requests contact the GitHub REST API and send the
selected token to GitHub. Official runner downloads contact GitHub release
hosts and require no account token. The app sends no telemetry. The operating
system's networking, proxy, crash-reporting, and storage policies still apply.

Remove a profile from Accounts or run `ghrunner account remove ID` to remove
its local credential. Revoking a GitHub token takes place in GitHub settings.
