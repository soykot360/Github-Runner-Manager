# Privacy

The application stores profile identifiers and GitHub logins in a local
SQLCipher database. GitHub tokens and the database key are stored in the
active user's operating-system credential vault. A portable profile backup
encrypts profile metadata with the chosen passphrase. Tokens and the database
key stay in the vault.

GitHub account and inventory requests contact the GitHub REST API and send the
selected token to GitHub. Official runner downloads contact GitHub release
hosts and require no account token. Update checks contact GitHub and, to verify
signatures, Sigstore, without account credentials. Toolchains are downloaded from
their publishers when you install them. The app sends no telemetry. The operating
system's networking, proxy, crash-reporting, and storage policies still apply.

The Desktop can manage other computers you add, over your own SSH connection.
Their addresses and the names you give them are kept in the app's local
preferences. Importing reads host names from `~/.ssh/config`, never keys. GitHub
accounts stay on this computer; another computer receives only a runner
registration or removal token, valid for an hour.

Remove a profile from Accounts or run `ghrunner account remove ID` to remove
its local credential. Revoking a GitHub token takes place in GitHub settings.
