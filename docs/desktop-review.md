# Desktop design review

The Desktop was reviewed screen by screen against IBM Carbon (Gray 10 light,
Gray 100 dark, IBM Plex) before the redesign. Screenshots come from the same
mocked backend (`desktop/ui/tests/gallery.spec.ts`), at the minimum
(760 × 520) and default (1120 × 760) window sizes, in Chromium and WebKit.
CI keeps the full set for each commit as the `desktop-screenshots` artifact;
pixel baselines (`tests/__screenshots__`) were updated only after review.

This page records that review, so its pictures show the Desktop of the time.
Since then each runner has its own page (0.1.1-beta.2), and 0.1.1-beta.3 added
**Computers** and moved toolchains, runner packages, runner groups and the
repository and organization lists to the CLI. The [user guide](guide/README.md)
shows the current screens.

## Issue register

| # | Screen | State | Severity | Found | Expected, and now |
| --- | --- | --- | --- | --- | --- |
| 1 | Runners | Minimum window, long names | High | The table was wider than the window: the Actions column was cut off, so a runner could not be controlled without resizing. | Every column, actions included, stays inside the smallest window; long names wrap. Startup is shown under the service state instead of in its own column. Test: `row actions stay inside the smallest window`. |
| 2 | Header, every screen | Any | High | No current account was visible; each screen had its own account picker, and GitHub actions used whichever one was chosen there. | One **GitHub account** picker in the top bar, used by every GitHub action and shown on every screen. Unsupported (Enterprise) profiles are not offered. |
| 3 | Runners | Any | High | Runners on this computer and runners on GitHub shared one page, under one heading, with different accounts. | Navigation groups **This computer** (Runners, Operations), **GitHub** (Runners on GitHub, Repositories, Organizations, Runner groups) and **Settings**. |
| 4 | Runner actions | Busy runner | High | Stop, Restart, Don't start at boot and Repair ran at once, with no statement of what they change; a running job was cancelled without warning. | Each opens a dialog with the plan from the shared Go service (`PlanRunnerControl`), warns when a job is running or its state is unknown, and needs consent to cancel it. |
| 5 | Accounts | First run, no account | High | Adding a runner without an account was hidden behind Accounts; the two ways to start were not explained. | The first screen offers **Add runner with a token** and **Connect GitHub account**, each with what it needs and keeps. |
| 6 | Connect account | Choosing a method | Medium | One dialog mixed GitHub CLI, PAT and App paths; permissions were explained only in a collapsed guide. | A chooser names every method with what it reads, where the secret lives and which permission runner changes need. |
| 7 | Add runner | Target step | High | Enterprise and custom-host URLs were offered (`https://HOST/enterprises/NAME`). | github.com repository or organization URLs only, with the permission the account needs. Legacy records are flagged, not routed. |
| 8 | Add runner | User and access | Medium | User, folders, Docker and network on one long page; the outbound option read like a destination allowlist and sat next to the SSH login denial. | Separate steps: *Operating-system user and work folder*, then *Folders, Docker, network and limits*. The outbound option is labelled a port filter ("any host"), apart from the inbound SSH/SFTP denial; macOS states its limit. |
| 9 | Accounts | Failed verification | Medium | An expired or revoked credential showed an error with no way forward. | The error offers the matching repair: Replace token, Replace the App key, Connect again with GitHub CLI (with `gh auth refresh`), or Sign in again. |
| 10 | Runners | Legacy (GHES) runner | High | Not applicable before; after removal of Enterprise support such a runner needed a safe path. | Flagged **Unsupported target** with a migration link; Remove keeps it local-only (unregister disabled, explained). |
| 11 | Runners, Accounts | Warning text | Medium (WCAG 1.4.3) | Red warning text in table rows was 3.9:1 on the row background. | Status tags carry the colour; the text is primary at weight 600 (axe passes in light and dark). |
| 12 | Dialogs | Screen reader | Medium (WCAG 4.1.2) | Carbon named dialogs after their small label (the runner's repository), not their heading. | Dialogs are named by their heading and described by the label. |
| 13 | Runner details | Any | Medium | Logs, labels, security controls, toolchains and lifecycle were scattered across a menu. | A details view per runner: overview, access and security, toolchains, lifecycle. |
| 14 | Lists | Loading, empty, error, slow | Low | Empty and error states existed but had no retry or search. | Search on runners and accounts, a loading message, empty states with the next step, and Try again on errors. |

## Before and after

| Before | After |
| --- | --- |
| ![Runners at the minimum window: the Actions column is cut off](images/desktop-review/before-runners-minimum.png) | ![Runners at the minimum window: every column fits, a legacy runner is flagged](images/desktop-review/after-runners-minimum.png) |
| ![Accounts with no visible current account](images/desktop-review/before-accounts.png) | ![Accounts in the dark theme: current account in the top bar, legacy profile flagged](images/desktop-review/after-accounts-dark.png) |
| ![Runner actions menu: Stop runs at once](images/desktop-review/before-runner-actions.png) | ![Stop dialog: plan, running-job warning and consent](images/desktop-review/after-runner-stop.png) |
| ![Add runner offering enterprise and custom-host URLs](images/desktop-review/before-add-runner.png) | ![Add runner network step: port filter, not an allowlist](images/desktop-review/after-add-runner-network.png) |
| ![Connect dialog mixing methods](images/desktop-review/before-connect.png) | ![Connect chooser explaining each method](guide/images/accounts-connect.png) |
| (no first-run screen) | ![First run: add runner with a token or connect an account](images/desktop-review/after-onboarding.png) |
| (no details view) | ![Runner details: overview, access, toolchains, lifecycle](images/desktop-review/after-runner-details.png) |

## Checked

- Light, dark and system themes; minimum, default and wide windows; long
  names; sparse and large inventories; slow and failing responses; menus and
  dialogs over the page (`layout.spec.ts`).
- Keyboard use, focus restored after dialogs, accessible names, contrast and
  axe WCAG 2.x A/AA in both themes (`layout.spec.ts`, `accounts.spec.ts`,
  `runners.spec.ts`).
- Up to 0.1.1-beta.2, the installed app on all six Desktop targets through each platform's
  accessibility API (*Desktop click-through* jobs, see
  [acceptance](https://github.com/soykot360/Github-Runner-Manager/blob/v0.1.1-beta.2/docs/acceptance.md)).
