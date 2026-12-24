//go:build !windows

package desktopbackend

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

// localShell runs the programs meant for another computer in this shell, with
// stand-ins for the commands that would change it.
func localShell(t *testing.T, commands map[string]string) (dir string) {
	t.Helper()
	dir = t.TempDir()
	for name, body := range commands {
		if err := os.WriteFile(filepath.Join(dir, name), []byte("#!/bin/sh\n"+body+"\n"), 0o700); err != nil { // #nosec G306 -- it must be executable
			t.Fatal(err)
		}
	}
	real := sshCommand
	t.Cleanup(func() { sshCommand = real })
	sshCommand = func(ctx context.Context, _, program string) *exec.Cmd {
		cmd := exec.CommandContext(ctx, "sh", "-c", "echo Welcome; "+program)
		cmd.Env = append(os.Environ(), "PATH="+dir+":"+os.Getenv("PATH"), "OUT="+dir, "TMPDIR="+dir)
		return cmd
	}
	return dir
}

const checksum = `read -r sum file; [ "$(openssl dgst -sha256 -r "$file" | cut -d" " -f1)" = "$sum" ]`

func TestSendPackage(t *testing.T) {
	pkg := filepath.Join(t.TempDir(), "app.deb")
	if err := os.WriteFile(pkg, []byte("package"), 0o600); err != nil {
		t.Fatal(err)
	}
	sum := sha256.Sum256([]byte("package"))
	digest := hex.EncodeToString(sum[:])
	for _, tt := range []struct {
		name, apt, id, sudo, digest, want, ran string
	}{
		{"root", `echo "$@" >>"$OUT/ran"`, "echo 0", "exit 9", digest, "", "install"},
		{"sudo", `echo "$@" >>"$OUT/ran"`, "echo 1000", `shift; exec "$@"`, digest, "", "install"},
		{"stale package lists", `echo "$@" >>"$OUT/ran"; case "$*" in *update*) touch "$OUT/fresh";; esac; [ -e "$OUT/fresh" ]`, "echo 0", "exit 9", digest, "", "update"},
		{"no rights", `echo "$@" >>"$OUT/ran"`, "echo 1000", "exit 1", digest, "sudo without a password", ""},
		{"damaged transfer", `echo "$@" >>"$OUT/ran"`, "echo 0", "exit 9", strings.Repeat("0", 64), "did not reach", ""},
		{"apt fails", `echo "$@" >>"$OUT/ran"; echo "E: Permission denied"; exit 100`, "echo 0", "exit 9", digest, "APT on server could not install the package: E: Permission denied", "install"},
		{"connection lost", `echo "$@" >>"$OUT/ran"; kill -PIPE $PPID`, "echo 0", "exit 9", digest, "may still finish there", "install"},
	} {
		t.Run(tt.name, func(t *testing.T) {
			dir := localShell(t, map[string]string{"apt-get": tt.apt, "id": tt.id, "sudo": tt.sudo, "sha256sum": checksum})
			err := sendPackage(context.Background(), "server", pkg, tt.digest)
			if tt.want == "" && err != nil || tt.want != "" && (err == nil || !strings.Contains(err.Error(), tt.want)) {
				t.Errorf("got %v, want %q", err, tt.want)
			}
			ran, _ := os.ReadFile(filepath.Join(dir, "ran"))
			if tt.ran == "" && len(ran) > 0 || !strings.Contains(string(ran), tt.ran) {
				t.Errorf("apt-get ran %q, want %q", ran, tt.ran)
			}
			if left, _ := filepath.Glob(filepath.Join(dir, "tmp.*")); len(left) > 0 {
				t.Errorf("left behind: %v", left)
			}
		})
	}
	if err := sendPackage(context.Background(), "server", pkg, `x"; id #`); err == nil {
		t.Error("a checksum that is not one reached the shell")
	}
}

func TestUbuntuSystem(t *testing.T) {
	for answer, want := range map[string]string{
		"Linux x86_64 ubuntu 26.04": "26.04 amd64", "Linux aarch64 ubuntu 24.04": "24.04 arm64",
		"Linux x86_64 debian 13": "", "Darwin arm64 unknown unknown": "", "Linux riscv64 ubuntu 26.04": "", "": "",
	} {
		release, arch, err := ubuntuSystem(answer)
		if got := strings.TrimSpace(release + " " + arch); got != want || (err == nil) != (want != "") {
			t.Errorf("%q: %q %v, want %q", answer, got, err, want)
		}
	}
	localShell(t, map[string]string{"uname": `[ "$1" = -s ] && echo Linux || echo x86_64`})
	if got, err := runOn(context.Background(), "server", probeProgram, nil); err != nil || !strings.HasPrefix(got, "Linux x86_64 ") || len(strings.Fields(got)) != 4 {
		t.Errorf("probe: %q %v", got, err)
	}
	if _, err := (&Console{}).InstallOnComputer(context.Background(), "-oProxyCommand=sh", "cli"); err == nil {
		t.Error("an address ssh could read as an option was used")
	}
}

func TestInstalledProducts(t *testing.T) {
	for installed, want := range map[string]string{"ghrunner-cli": "cli", "ghrunner-cli ghrunner-desktop": "desktop cli", "": ""} {
		// The real query must arrive unexpanded; a removed package keeps its settings.
		localShell(t, map[string]string{"dpkg-query": `[ "$3" = '${db:Status-Status}' ] || exit 2
case " ` + installed + ` " in *" $4 "*) printf installed;; *) printf config-files;; esac`})
		got, err := installedProducts(context.Background(), "server")
		if strings.Join(got, " ") != want || (err == nil) != (want != "") {
			t.Errorf("%q: %v %v, want %q", installed, got, err, want)
		}
	}
}
