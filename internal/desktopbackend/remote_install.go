package desktopbackend

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"regexp"
	"strings"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/noconsole"
)

// marker starts each answer, to tell it from a greeting of the other shell.
const marker = "ghrunner-setup:"

const probeProgram = `sh -c 'if [ -r /etc/os-release ]; then . /etc/os-release; fi; echo "` + marker + `$(uname -s) $(uname -m) ${ID:-unknown} ${VERSION_ID:-unknown}"'`

// installedProgram names the app's installed packages. The command-line tool is
// last: it is the one that answers, so an update that stops halfway is offered again.
const installedProgram = `sh -c 'p=; for n in desktop cli; do [ "$(dpkg-query -W -f "\${db:Status-Status}" "ghrunner-$n" 2>/dev/null)" = installed ] && p="$p $n"; done; echo "` + marker + `$p"'`

// installProgram reads the package from standard input, checks that all of it
// arrived and installs it. APT writes to a file, so it finishes what it started
// even if the connection drops. DIGEST is replaced by the verified checksum.
const installProgram = `sh -c 's=; if [ "$(id -u)" != 0 ]; then s="sudo -n"; $s true 2>/dev/null || { echo "` + marker + `sudo"; exit 1; }; fi; ` +
	`d=$(mktemp -d) || exit 1; trap "rm -rf \"$d\"" EXIT; trap "exit 1" HUP PIPE TERM; cat > "$d/ghrunner.deb"; ` +
	`echo "DIGEST  $d/ghrunner.deb" | sha256sum -c >/dev/null 2>&1 || { echo "` + marker + `transfer"; exit 1; }; ` +
	`apt() { $s env DEBIAN_FRONTEND=noninteractive apt-get -o DPkg::Lock::Timeout=60 "$@" >"$d/log" 2>&1 </dev/null; }; ` +
	`add() { apt --no-remove -y install "$d/ghrunner.deb"; }; ` +
	`add || { apt update; add; } || { echo "` + marker + `apt $(tail -n 4 "$d/log" | tr "\n" " ")"; exit 1; }; echo "` + marker + `done"'`

var sha256Digest = regexp.MustCompile(`^[0-9a-f]{64}$`)

// InstallOnComputer puts this version of the app on an Ubuntu computer that
// does not have it, as the command-line tool or the Desktop. With the product
// "installed" it updates what is there, for a version too old to be asked. The release is
// verified here, so the other computer needs no access to GitHub for it. It
// returns the version that answers afterwards.
func (c *Console) InstallOnComputer(ctx context.Context, computer, product string) (string, error) {
	if !validComputer(computer) {
		return "", errors.New("enter an SSH address such as laptop, user@host or ssh://user@host:2222")
	}
	if product != "cli" && product != "desktop" && product != "installed" {
		return "", errors.New("choose the command-line tool or the desktop app")
	}
	ctx, cancel := context.WithTimeout(ctx, 20*time.Minute)
	defer cancel()
	system, err := runOn(ctx, computer, probeProgram, nil)
	if err != nil {
		return "", err
	}
	ubuntu, arch, err := ubuntuSystem(system)
	if err != nil {
		return "", fmt.Errorf("%s %w", computer, err)
	}
	products := []string{product}
	if product == "installed" {
		if products, err = installedProducts(ctx, computer); err != nil {
			return "", err
		}
	}
	dir, err := os.MkdirTemp("", "ghrunner-install-")
	if err != nil {
		return "", err
	}
	defer os.RemoveAll(dir)
	for _, product := range products {
		release, err := appupdate.DownloadForUbuntu(ctx, buildinfo.Version, product, ubuntu, arch, dir)
		if err != nil {
			return "", err
		}
		if err := sendPackage(ctx, computer, release.Path, release.Artifact.SHA256); err != nil {
			return "", err
		}
	}
	var version string
	err = c.callHost(ctx, computer, &version, "Version")
	return version, err
}

func installedProducts(ctx context.Context, computer string) ([]string, error) {
	answer, err := runOn(ctx, computer, installedProgram, nil)
	if err != nil {
		return nil, err
	}
	products := strings.Fields(answer)
	if len(products) == 0 {
		return nil, fmt.Errorf("the GitHub Runner Manager on %s was not installed from a package, so it can't be updated from here; update it there once", computer)
	}
	return products, nil
}

func sendPackage(ctx context.Context, computer, path, digest string) error {
	if !sha256Digest.MatchString(digest) {
		return errors.New("invalid package checksum")
	}
	file, err := os.Open(path) // #nosec G304 -- the package just downloaded into a private directory.
	if err != nil {
		return err
	}
	defer file.Close()
	answer, err := runOn(ctx, computer, strings.Replace(installProgram, "DIGEST", digest, 1), file)
	problem, failed := strings.CutPrefix(answer, "apt ")
	switch {
	case failed:
		return fmt.Errorf("APT on %s could not install the package: %s", computer, strings.TrimSpace(problem))
	case answer == "sudo":
		return fmt.Errorf("installing on %s needs root, or an account that can run sudo without a password", computer)
	case answer == "transfer":
		return fmt.Errorf("the package did not reach %s completely; nothing was installed. Try again", computer)
	case err != nil:
		return fmt.Errorf("%w. The installation may still finish there; check the connection before trying again", err)
	case answer != "done":
		return fmt.Errorf("the installation on %s did not finish", computer)
	}
	return nil
}

// ubuntuSystem reads the answer of probeProgram.
func ubuntuSystem(answer string) (release, arch string, err error) {
	parts := strings.Fields(answer)
	if len(parts) != 4 {
		return "", "", errors.New("did not say which system it runs")
	}
	arch = map[string]string{"x86_64": "amd64", "aarch64": "arm64"}[parts[1]]
	if parts[0] != "Linux" || parts[2] != "ubuntu" || arch == "" || parts[3] != "24.04" && parts[3] != "26.04" {
		return "", "", fmt.Errorf("runs %s %s (%s). From here the app can only be installed on Ubuntu 24.04 and 26.04; install the package for that system there yourself", parts[2], parts[3], parts[0])
	}
	return parts[3], arch, nil
}

// runOn runs one of the fixed programs above on another computer and returns
// the last answer it marked, also when it failed.
func runOn(ctx context.Context, computer, program string, in io.Reader) (string, error) {
	cmd := sshCommand(ctx, computer, program)
	cmd.WaitDelay = 5 * time.Second
	noconsole.Hide(cmd)
	var stdout, stderr bytes.Buffer
	cmd.Stdin = in
	cmd.Stdout, cmd.Stderr = &limitedWriter{w: &stdout, left: 64 << 10}, &limitedWriter{w: &stderr, left: 8 << 10}
	err := cmd.Run()
	if ctx.Err() != nil {
		return "", context.Cause(ctx)
	}
	answer := ""
	for line := range strings.Lines(stdout.String()) {
		if rest, ok := strings.CutPrefix(strings.TrimSpace(line), marker); ok {
			answer = rest
		}
	}
	if errors.Is(err, exec.ErrNotFound) {
		return "", fmt.Errorf("could not start ssh; install the OpenSSH client: %w", err)
	}
	if err != nil {
		return answer, connectionError(computer, stderr.String(), err)
	}
	return answer, nil
}
