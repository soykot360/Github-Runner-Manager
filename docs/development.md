# Development guide

Follow the platform dependencies in the [README](../README.md#build-and-test). Run commands
from the repository root.

```sh
npm --prefix desktop/ui ci --ignore-scripts
npm --prefix desktop/ui run wasm
npm --prefix desktop/ui run build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --package ghrunner-desktop
python3 -m unittest discover -s .github/scripts -p 'test_*.py'
actionlint
```

## Layout

| Folder | What it holds |
| --- | --- |
| `crates/core` | Accounts, the GitHub API, runner setup and operation, toolchains, updates and the privileged helper |
| `crates/backend` | What the Desktop calls, and the remote end for other computers |
| `crates/cli` | The `ghrunner` command and its interactive manager |
| `crates/desktop` | The Desktop's window, icon, notifications and start at login |
| `crates/ui` | The Desktop's interface, compiled to WebAssembly |
| `crates/ui-build` | Compiles `crates/ui` into `desktop/ui/pkg` |
| `desktop/ui` | Styles, fonts, the page that loads the interface, and its browser tests |

## Desktop interface

The interface is written in Rust with [Yew](https://yew.rs). It draws the markup of IBM Carbon's
components itself and uses Carbon's stylesheet, tokens and IBM Plex.
`desktop/ui/src/app.scss` holds the theme, shell and layout rules, and
`crates/ui/src/carbon.rs`, `overlay.rs` and `shared.rs` the shared controls,
dialog, notice, empty state and resource picker. Follow these rules instead of styling individual screens:

- Every visible text goes through `t("…")`, or `tr!("… {0}", value)` with values, from
  `crates/ui/src/i18n.rs`. Its English text is the key in `crates/ui/languages/*.json`; a unit test
  names each text a language lacks. A new language is one more file and one line in `LANGUAGES`.
- The Carbon theme lives on `<html>` (`data-theme` for a user choice, the
  system setting otherwise), so the body, native window and portalled overlays
  always share it. Use Carbon tokens, never hard-coded colours.
- The shell fills the window. Only the content area and navigation scroll.
- Page actions are `md` buttons in a `.toolbar` with one primary action.
  Table and dialog actions are `sm`. Fields sit in a `.form-row` and wrap.
- Open dialogs with `Dialog`: it renders on `<body>`, makes the application
  inert behind it and returns focus to the control that opened it.
- Pick repositories and organizations with `ResourcePicker`. It searches
  case-insensitively and renders at most 100 matching options.
- Give every optional child of an element a fixed place: `if … {}` or
  `{ option.unwrap_or_default() }`, and `<>{ for … }</>` for a list with
  siblings. Yew otherwise shifts the siblings and rebuilds them, which loses
  focus and state. A component with nothing to show returns `anchor()`.

The minimum window is 600 × 400 points. Layouts are tested from that size to
2560 × 1440, and the default is 1120 × 760. Tables use the whole width; text of
any length in a table cell goes in `LongText`, which shows two lines and
**Show all**.

```sh
npm --prefix desktop/ui run wasm
npm --prefix desktop/ui run build
npm --prefix desktop/ui test           # layout, theme, keyboard and axe checks in Chromium and WebKit
npm --prefix desktop/ui run test:visual  # pixel comparison in the pinned Playwright container (Docker)
```

Chromium stands in for WebView2 and WebKit for WKWebView and WebKitGTK. The
tests answer the backend's calls with fixtures from `desktop/ui/tests/fixtures.ts`.
Install both browsers once with `npx playwright install chromium webkit` in
`desktop/ui`.
The CI smoke tests still launch the native application on every platform.
Pixel baselines live in `desktop/ui/tests/__screenshots__`. After an
intended visual change, run `npm run test:visual -- --update-snapshots=all`,
then review every changed image before committing it. Without Docker, take the
`*-actual.png` files from the `ui-test-report` artifact of the CI run.

The pictures in the user guide come from the same fixtures. After a visible
change, build the UI and copy the `light-default` Chromium pictures to
`docs/guide/images`:

```sh
cd desktop/ui
GALLERY_DIR=/tmp/gallery npx playwright test gallery --project=chromium --grep "light default"
```

`docs/guide/cli-reference.md` is generated. After changing a command, run
`UPDATE_CLI_REFERENCE=1 cargo test --package ghrunner reference`.

The desktop build embeds the frontend bundle. The CLI can be built separately
with `cargo build --package ghrunner`. The CI matrix checks native vault integration,
SQLCipher, desktop startup, and the staged upstream runner executable.

### How CI runs

The jobs' steps are in `.github/scripts/ci.sh`. Every Linux job runs in a
Docker-in-Docker sandbox that is thrown away with its images and volumes when
the job ends: `scripts/ci-dind.sh` starts it, and `ci.sh box HOST STEP` runs the
step inside it in the pinned Ubuntu, Fedora or Playwright container. Windows and
macOS can't run there, so their jobs run the same steps on GitHub's own machines;
the `cross` job lints their code on Linux to show mistakes early.
CodeQL's analysis, the final gate and the steps that only talk to GitHub
(checkout, artifacts, dependency review, attestations) stay outside the sandbox.
`scripts/ci-dind.sh` works in GitHub Actions only: it copies the whole workspace,
and its cleanup empties it.

Schema migrations are applied in a transaction during SQLCipher initialization.
Preserve old rows, increment the schema version for schema changes, and test
opening the previous format. The [architecture](architecture.md) describes
module boundaries. The [release policy](release-policy.md) describes promotion.
