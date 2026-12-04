# GitHub authentication

Open **Accounts → Connect account** and pick an available method.

![Native desktop connection dialog offering GitHub CLI and personal access token connections](images/connect-account.png)

- **GitHub CLI** connects a session already signed in with the official
  `gh` CLI. Choose the displayed login and hostname. Use GitHub CLI 2.105.0
  or later, with access to its credential store. The app resolves your chosen
  session when needed and keeps no credential copy. It also leaves the active
  account and configuration unchanged. To reauthenticate, use `gh auth login`
  in Terminal and refresh the session in the app.
- **Personal access token** works without GitHub CLI. Paste a token to detect
  its format, validate its identity, and check basic discovery. You can save a
  limited account and check runner access to a specific resource afterward.
- **Authorize in browser** appears when the deployment configures a GitHub
  OAuth App. Get a device code, open GitHub in your system browser, enter the
  code, and approve. The default asks for organization read access. Private
  repository access is optional and requests the broad OAuth `repo` scope.
  Use a fine-grained PAT for narrower repository grants.
- **GitHub App** acts as one installation of an App you own. Enter the App ID,
  choose its `.pem` private key, then pick the installation (a user or an
  organization). The key is stored in the operating system vault as compact
  DER; the app signs a 9-minute JWT and requests 1-hour installation tokens
  itself, caching each until 5 minutes before it expires. The key never
  reaches the Desktop window. Use **Replace key** after generating a new key on
  GitHub; the new key must work before the old one is replaced.

### GitHub App permissions

| Runner scope | Repository or organization permission |
| --- | --- |
| Repository runners | Repository *Administration: read and write*, *Metadata: read* |
| Organization runners and groups | Organization *Self-hosted runners: read and write* |
| Discovery | *Metadata: read*; organizations come from the installation's account |

Installation tokens have no user, so **Verify identity** reports the App and
installation instead of a login. Enterprise runner endpoints don't accept App
installation tokens; use a classic token with `manage_runners:enterprise`.

```sh
ghrunner account app-installations --app-id 123456 --key-file app.pem
ghrunner account add-app --app-id 123456 --key-file app.pem --installation 7890
ghrunner account rotate-app-key ID --key-file new.pem
```

The key file must be a regular file of at most 16 KiB holding an RSA key of at
least 2048 bits (PKCS#1 or PKCS#8 PEM). Delete the downloaded copy once it is
saved.

### GitHub Enterprise Server and GHE.com

Personal access tokens and GitHub Apps accept a host: enter it in the
**GitHub host** field, or pass `--host HOST` to `account add` or `add-app`.
GHES uses `https://HOST/api/v3`; GHE.com tenants (`SUBDOMAIN.ghe.com`) use
`https://api.SUBDOMAIN.ghe.com`. The token settings link opens on that host.

GitHub CLI profiles can use GitHub.com, a configured GHE.com tenant, or a
configured GitHub Enterprise Server over HTTPS. API coverage depends on the
server version and permissions. GitHub.com was exercised live; GHES and GHE.com
are covered by Go tests against a mocked API until an enterprise tenant is
available for live verification.

```sh
ghrunner account gh-sessions
ghrunner account connect-gh github.com LOGIN
ghrunner account list
ghrunner account rename ID "On-call account"
ghrunner account default ID
ghrunner --account ID account check-access identity
ghrunner --account ID repos
```

### Configure a deployment's OAuth App

1. Register a free OAuth App under the maintainer's GitHub **Settings →
   Developer settings → OAuth Apps**. Provide the application name, project
   homepage, and a valid callback URL under your control for GitHub's form.
   The device flow uses GitHub's verification page and has no callback handler.
2. Enable **Device Flow** in the app settings. Set the public client ID in
   `GHRUNNER_OAUTH_CLIENT_ID` for the app process. Distributor builds can use
   Go linker symbol `github.com/soykot360/Github-Runner-Manager/internal/accounts.publicOAuthClientID`.
   Device authorization uses only the public client ID.
3. Run `ghrunner account connect-browser` or use **Authorize in browser** in
   Desktop. The CLI prints the device URL and code on standard error and
   emits profile JSON on success. Use `--private-repos` only when needed.

Production preview packages use PAT and GitHub CLI by default. This deployment
integration requires an OAuth App client ID before browser sign-in is available.

[Register a GitHub OAuth App](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app) ·
[GitHub device flow](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps#device-flow) ·
[GitHub CLI authentication status](https://cli.github.com/manual/gh_auth_status)

## Create a fine-grained token

![Native desktop permission guide showing a repository runner inventory checklist](images/permission-guide.png)

1. Open **GitHub Settings → Developer settings → Personal access tokens → Fine-grained tokens → Generate new token**.
2. Give it an identifiable name and an expiration that fits the work.
3. Select the correct resource owner. For repository work, select **Only select repositories** and choose the required repositories.
4. Use the read permissions below for the features you want.
5. Generate the token, enter it in the masked field, and choose **Validate connection and access**. Save the connection once you have reviewed the results.

[Open GitHub fine-grained token settings](https://github.com/settings/personal-access-tokens/new)

## Create a classic token

Follow the same GitHub settings path and select **Tokens (classic) → Generate
new token (classic)**. Set a useful expiration and use the documented scopes
for the target. Classic scopes can expand access to unrelated repositories
and organizations. Prefer the fine-grained token when the endpoint supports it.

[Open GitHub classic token settings](https://github.com/settings/tokens/new)

| Feature and official API | Fine-grained permission | Classic scope and consequences |
| --- | --- | --- |
| Identify the user with `GET /user` | No additional permission for basic identity | Identity check does not prove resource access |
| Discover selected repositories with `GET /user/repos` or `GET /repos/{owner}/{repo}` | Repository **Metadata: Read**, normally included | Access remains subject to repository visibility and the user's access |
| Discover organizations with `GET /user/orgs` | No additional permission documented for the list call | GitHub filters the organizations by the authorization. `read:org` can expose memberships and teams when those calls are needed |
| List or inspect runners with `GET /repos/{owner}/{repo}/actions/runners` | Repository **Administration: Read** | GitHub documents `repo`, including for public repositories. The account also needs administrator access. `public_repo` alone is insufficient |
| List organization runners and groups with `GET /orgs/{org}/actions/runners` or `GET /orgs/{org}/actions/runner-groups` | Organization **Self-hosted runners: Read** | `admin:org` is broader than inventory. GitHub documents an additional `repo` requirement for applicable private repository access |
| List enterprise runners or groups with `GET /enterprises/{enterprise}/actions/runners` or `GET /enterprises/{enterprise}/actions/runner-groups` | These enterprise Cloud endpoints exclude fine-grained tokens and GitHub App tokens | `manage_runners:enterprise` and appropriate enterprise access |
| Registration/removal token endpoints, runner labels, and runner deletion | Repository **Administration: Write** or organization **Self-hosted runners: Write**, as documented for the endpoint | Broader runner administration. These writes are unnecessary for this preview |
| Assign repositories to an organization runner group | Organization **Self-hosted runners: Write** and the endpoint's required repository **Metadata: Read** | Group access changes are unavailable in this preview |
| List workflow runs and jobs | Repository **Actions: Read** | Select only scopes the individual endpoint documents. Monitoring is unavailable in this preview |
| Dispatch, cancel, or rerun workflows | Repository **Actions: Write** | Workflow execution and changing workflow files are separate. The `workflow` scope can apply to editing workflow files and is unnecessary for runner inventory |
| Edit repository files | Repository **Contents: Write** only for explicitly authorized file mutations | Neither Contents read nor write is required for the preview's runner inventory |

[Runner API](https://docs.github.com/en/rest/actions/self-hosted-runners) ·
[Enterprise runner API](https://docs.github.com/en/enterprise-cloud@latest/rest/actions/self-hosted-runners) ·
[Runner group API](https://docs.github.com/en/rest/actions/self-hosted-runner-groups) ·
[Fine-grained endpoint permission reference](https://docs.github.com/en/rest/authentication/permissions-required-for-fine-grained-personal-access-tokens)

Repository deletion, SSH and GPG keys, billing, package deletion, webhooks,
secrets, Copilot, issues, pull requests, deployments, and broad enterprise
administration are unnecessary for the verified preview features.

## Validate, rotate, and troubleshoot

Use **Check access** on a saved profile or run
`ghrunner --account ID account check-access repo OWNER REPOSITORY`.
Use `org ORGANIZATION` or `enterprise ENTERPRISE` for other targets.
The probe checks identity, resource visibility, runner inventory and applicable
group listing. GitHub can hide inaccessible resources behind a 404. The
wizard presents SAML SSO, approval and rate-limit responses when GitHub
provides enough evidence. Expiration appears if GitHub returns a valid
expiration header. A 401 can mean an invalid, revoked, or expired token.
Read-only probing leaves mutation access unverified.

Generate a replacement token for the same GitHub account and use **Replace token**
before the existing token expires. For restricted organizations, obtain
approval for a fine-grained token or configure SAML SSO for a classic token
where GitHub requires it. **Remove** erases the local profile and vault
credential. Revoke a token in GitHub to end its remote access.

Short-lived runner registration and removal tokens are distinct from account
credentials.

[GitHub token lifecycle and organization policy](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens)
