# Third-party notices

GitHub Runner Manager is an independent project under the Apache License 2.0.
GitHub, Microsoft, Apple, and IBM do not sponsor or endorse it. Product names
identify the services and software with which it integrates.

Preview builds include a dependency inventory and license texts in
`third-party-notices.tar.gz`. Ubuntu packages place the archive under
`/usr/share/doc/ghrunner-cli/` or `/usr/share/doc/ghrunner-desktop/`.
The Go inventory is scoped to the selected native build. The npm inventory
includes the lockfile's runtime dependency graph and records which optional
packages were installed for that build. See the CycloneDX files for versions
and dependency relationships.

| Component | Upstream license |
| --- | --- |
| [Wails and its JavaScript runtime](https://github.com/wailsapp/wails) | MIT |
| [React](https://github.com/facebook/react) | MIT |
| [IBM Carbon](https://github.com/carbon-design-system/carbon) | Apache-2.0 |
| [IBM Plex](https://github.com/IBM/plex) | OFL-1.1 |
| [Cobra](https://github.com/spf13/cobra) | Apache-2.0 |
| [Go](https://go.dev/LICENSE) | BSD-3-Clause and bundled notices |
| [SQLCipher Community Edition](https://github.com/sqlcipher/sqlcipher/blob/master/LICENSE.md) | BSD-style license, © Zetetic LLC |

The Ubuntu and Fedora packages use the distribution-provided SQLCipher, GTK, and
WebKitGTK libraries. The distribution provides their notices in the respective packages. On macOS
the preview packages statically link SQLCipher Community Edition with the
operating system's CommonCrypto provider. The packages include the SQLCipher
and SQLite notices and a CycloneDX inventory of the native library. Windows
packages supply the linked MSYS2 runtime DLLs and their licenses. The
per-user installer also reproduces the NSIS license.
The official GitHub Actions runner is downloaded separately from GitHub under
its own license. Its files and bundled notices belong to that distribution.

The independently created project artwork has its own
[CC0 dedication](assets/branding/LICENSE.md). GitHub and GitHub Actions
are trademarks of their respective owner. This project is independent.
