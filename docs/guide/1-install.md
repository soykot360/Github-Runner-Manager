# 1. Install

[User guide](README.md) › Install

Download from [GitHub Releases](https://github.com/soykot360/Github-Runner-Manager/releases).
Each release has a **Desktop** package (the window app; on Windows it includes
the CLI) and a **CLI** package (`ghrunner`, also the right choice for a
server without a desktop).

| Computer | Desktop | CLI |
| --- | --- | --- |
| Ubuntu 26.04 | `ghrunner-desktop_VERSION_ARCH.deb` | `ghrunner-cli_VERSION_ARCH.deb` |
| Ubuntu 24.04 | `ghrunner-desktop_VERSION_ubuntu2404_ARCH.deb` | `ghrunner-cli_VERSION_ubuntu2404_ARCH.deb` |
| Fedora 45 | `ghrunner-desktop_VERSION_fedora45_ARCH.rpm` | `ghrunner-cli_VERSION_fedora45_ARCH.rpm` |
| macOS 26 | `ghrunner-desktop_VERSION_macos_ARCH.dmg` | `ghrunner-cli_VERSION_macos_ARCH.tar.gz` |
| Windows 11 | `ghrunner-desktop_VERSION_windows_ARCH.exe` (includes the CLI) | `ghrunner-cli_VERSION_windows_ARCH.zip` |

`ARCH` is `amd64` (Intel and AMD) or `arm64` (Apple Silicon, ARM servers and
Windows on ARM). Ubuntu 22.04 and older are not supported.

Already have the Desktop on one computer? It can install the app on your other
Ubuntu computers over SSH: see [other computers](4-operate.md#other-computers).

## Verify the download

Every release lists the SHA-256 of each file in `SHA256SUMS`. Download it next
to your package and compare:

```sh
sha256sum --ignore-missing -c SHA256SUMS          # Linux: prints "FILE: OK"
shasum -a 256 --ignore-missing -c SHA256SUMS      # macOS
```

On Windows, compare `Get-FileHash -Algorithm SHA256 FILE` with the line for
your file in `SHA256SUMS`. To also check the signatures and build provenance
with `gh` and `cosign`, see [installation and verification](../installation.md#verify-downloads).

## Ubuntu

```sh
version=0.1.1-beta.10    # the release you chose
arch=$(dpkg --print-architecture)
. /etc/os-release; series=$([ "$VERSION_ID" = 24.04 ] && echo ubuntu2404_)
base=https://github.com/soykot360/Github-Runner-Manager/releases/download/v$version
curl -fL -O "$base/ghrunner-cli_${version}_${series}${arch}.deb" -O "$base/SHA256SUMS"
sha256sum --ignore-missing -c SHA256SUMS
sudo apt install ./ghrunner-cli_${version}_${series}${arch}.deb
```

For the Desktop app, also download `ghrunner-desktop_…` and install both
files in one `apt install`. The app then appears in your applications menu.
On Ubuntu 24.04 the Desktop package also installs an AppArmor profile that
WebKit needs, so use the `.deb`, not the tarball.

The CLI package needs no desktop: on a server it installs only `ghrunner`
and a few libraries.

## Fedora

```sh
sudo dnf install ./ghrunner-cli_VERSION_fedora45_ARCH.rpm      # add the desktop .rpm for the app
```

The in-app updater does not handle Fedora; update with `dnf` from a newer
release.

## macOS

1. Open the `.dmg` and drag **GitHub Runner Manager** onto **Applications**.
2. The app is not notarized by Apple. The first time, macOS blocks it: open
   **System Settings → Privacy & Security** and choose **Open Anyway**.

For the CLI:

```sh
tar -xzf ghrunner-cli_VERSION_macos_ARCH.tar.gz
sudo install -m 0755 ghrunner-cli/ghrunner /usr/local/bin/ghrunner
```

## Windows

Run the `.exe` installer. It installs for your user, includes the CLI, and
adds **GitHub Runner Manager** to the Start menu. The CLI is
`%LOCALAPPDATA%\Programs\GitHub Runner Manager\ghrunner.exe`. Windows
SmartScreen may warn because the installer has no paid code-signing
certificate; verify the download first, then choose **More info → Run anyway**.

## Where to install

Changing runners needs administrator approval, and the app only asks for it
from a copy that other accounts cannot replace. Packages already install there
(`/usr/bin`, `/Applications`, `%LOCALAPPDATA%\Programs`). If you unpack a
tarball on Linux, copy `ghrunner` into a root-owned folder such as
`/usr/local/bin`, not your home folder.

## Check the installation

```sh
ghrunner version     # prints the version, e.g. 0.1.1-beta.10
ghrunner doctor      # OS, architecture, and whether git, docker and the service manager are present
```

In the Desktop, **About** shows the version.

### Linux: the account vault

Saved accounts keep their secrets in Secret Service, which a desktop session
already runs. A server without a desktop has none. On a server, either:

- **Use registration tokens (recommended).** Skip saved accounts and add,
  and remove, runners with a one-hour token from GitHub, as the
  [quick start](README.md#quick-start) does. Nothing else is installed.
- **Or run a keyring for account commands.** `gnome-keyring` without its
  recommended packages adds about 70 libraries (GTK among them), but no
  desktop and no login (PAM) changes. Start it in a D-Bus session whenever
  you need saved accounts:

  ```sh
  sudo apt install --no-install-recommends gnome-keyring
  dbus-run-session -- bash
  read -rsp 'Keyring passphrase: ' p; echo
  printf %s "$p" | gnome-keyring-daemon --unlock --components=secrets >/dev/null; unset p
  ghrunner manager      # or any account command, in this same shell
  ```

  The first unlock creates the keyring with the passphrase you type; use the
  same one every time.

## Shell completion

```sh
ghrunner completion bash --help      # also zsh, fish and powershell
```

Next: [connect GitHub](2-connect-github.md).
