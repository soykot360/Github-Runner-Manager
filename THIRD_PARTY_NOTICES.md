# Third-party notices

GitHub Runner Manager is an independent project under the Apache License 2.0.
GitHub, Microsoft, Apple, and IBM do not sponsor or endorse it. Product names
identify the services and software with which it integrates.

Preview builds include a dependency inventory and license texts in
`third-party-notices.tar.gz`. Ubuntu packages place the archive under
`/usr/share/doc/ghrunner-cli/` or `/usr/share/doc/ghrunner-desktop/`.
The Rust inventory (`rust/inventory.csv`) is scoped to the selected native build
and names the source of every package. The npm inventory includes the lockfile's
runtime dependency graph and records which optional packages were installed for
that build. See the CycloneDX files for versions and dependency relationships.

| Component | Upstream license |
| --- | --- |
| [Rust and its standard library](https://www.rust-lang.org/policies/licenses) | MIT or Apache-2.0, and bundled notices |
| [Tokio](https://github.com/tokio-rs/tokio) | MIT |
| [Yew](https://github.com/yewstack/yew) | MIT or Apache-2.0 |
| [WRY, TAO and tray-icon](https://github.com/tauri-apps) | MIT or Apache-2.0 |
| [IBM Carbon](https://github.com/carbon-design-system/carbon) | Apache-2.0 |
| [IBM Plex](https://github.com/IBM/plex) | OFL-1.1 |
| [Sigstore for Rust](https://github.com/sigstore/sigstore-rust) | Apache-2.0 |
| [Cobra](https://github.com/spf13/cobra), whose shell completion scripts the CLI prints | Apache-2.0 |
| [SQLCipher Community Edition](https://github.com/sqlcipher/sqlcipher/blob/master/LICENSE.md) | BSD-style license, © Zetetic LLC |
| [OpenSSL](https://github.com/openssl/openssl) | Apache-2.0 |
| [option-ext](https://github.com/soc/option-ext) | MPL-2.0, used unmodified; its source is at [crates.io](https://crates.io/crates/option-ext) |

Every package statically links SQLCipher Community Edition and OpenSSL. The
Linux desktop uses the distribution-provided GTK and WebKitGTK libraries, whose
notices the distribution provides. The Windows per-user installer also
reproduces the NSIS license.
The official GitHub Actions runner is downloaded separately from GitHub under
its own license. Its files and bundled notices belong to that distribution.

The independently created project artwork has its own
[CC0 dedication](assets/branding/LICENSE.md). GitHub and GitHub Actions
are trademarks of their respective owner. This project is independent.
