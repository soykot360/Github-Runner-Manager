# GitHub authentication

Open **Accounts → Connect account**. The wizard defaults to a fine-grained
personal access token for GitHub Cloud. Use **Token permission guide** to
select the resource owner, repository visibility and capability you want to
look up. Enter the owner and repository separately.

## Create a fine-grained token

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

Generate a replacement token for the same GitHub account and use **Rotate**
before the existing token expires. For restricted organizations, obtain
approval for a fine-grained token or configure SAML SSO for a classic token
where GitHub requires it. **Remove** erases the local profile and vault
credential. Revoke a token in GitHub to end its remote access.

Short-lived runner registration and removal tokens are distinct from account
credentials. The preview supports GitHub Cloud PATs and read-only inventory.
GitHub App connections, OAuth/device sign-in, GitHub Enterprise Server, and
manual runner registration are unavailable.

[GitHub token lifecycle and organization policy](https://docs.github.com/en/authentication/keeping-your-account-and-data-secure/managing-your-personal-access-tokens)
