package runners

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"
)

// NativeHost returns the host implementation for this operating system.
func NativeHost() Host { return linuxHost{} }

type linuxHost struct{}

func (linuxHost) OS() string { return "linux" }

func (linuxHost) LookupUser(name string) (Account, bool, error) {
	return lookupAccount(name, "sudo", "wheel", "admin", "root")
}

func (h linuxHost) CreateUser(name, home string) (Account, error) {
	if err := os.MkdirAll(filepath.Dir(home), 0o755); err != nil {
		return Account{}, err
	}
	if _, err := command(context.Background(), "/usr/sbin/useradd", "--system", "--user-group", "--create-home",
		"--home-dir", home, "--shell", "/usr/sbin/nologin", "--comment", "GitHub Actions runner", name); err != nil {
		return Account{}, fmt.Errorf("could not create user %s: %w", name, err)
	}
	if err := os.Chmod(home, 0o700); err != nil {
		return Account{}, err
	}
	a, _, err := h.LookupUser(name)
	return a, err
}

func (linuxHost) DeleteUser(a Account) error {
	if !strings.HasPrefix(a.Home, Base+"/home/") {
		return fmt.Errorf("refusing to delete %s: its home is not one the manager created", a.Name)
	}
	if _, err := command(context.Background(), "/usr/sbin/userdel", "--remove", a.Name); err != nil {
		return err
	}
	return os.RemoveAll(a.Home)
}

func aclEntry(a Account, access string) (string, bool) {
	perm := map[string]string{ReadOnly: "rX", ReadWrite: "rwX", "traverse": "--x"}[access]
	return "u:" + a.Name + ":" + perm, access != "traverse"
}

func (linuxHost) Grant(path string, a Account, access string) error {
	entry, recursive := aclEntry(a, access)
	if !recursive {
		_, err := command(context.Background(), "/usr/bin/setfacl", "-m", entry, path)
		return err
	}
	if _, err := command(context.Background(), "/usr/bin/setfacl", "-R", "-m", entry, path); err != nil {
		return err
	}
	// Default ACLs make new files and folders inherit the grant; they only exist on folders.
	return walkDirs(path, func(dir string) error {
		_, err := command(context.Background(), "/usr/bin/setfacl", "-d", "-m", entry, dir)
		return err
	})
}

func (linuxHost) Revoke(path string, a Account, access string) error {
	if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
		return nil
	}
	who := "u:" + a.Name
	if access == "traverse" {
		_, err := command(context.Background(), "/usr/bin/setfacl", "-x", who, path)
		return err
	}
	if _, err := command(context.Background(), "/usr/bin/setfacl", "-R", "-x", who, path); err != nil {
		return err
	}
	return walkDirs(path, func(dir string) error {
		_, err := command(context.Background(), "/usr/bin/setfacl", "-d", "-x", who, dir)
		return err
	})
}

func walkDirs(root string, visit func(string) error) error {
	return filepath.WalkDir(root, func(p string, d os.DirEntry, err error) error {
		if err != nil || !d.IsDir() {
			return err
		}
		return visit(p)
	})
}

func (linuxHost) CanAccess(ctx context.Context, a Account, path, mode string) bool {
	return canAccess(ctx, a, path, mode)
}

func (linuxHost) Docker() (DockerInfo, error) {
	_, binErr := exec.LookPath("docker")
	info := DockerInfo{Installed: binErr == nil, Mode: "none"}
	_, sockErr := os.Stat("/var/run/docker.sock")
	_, groupErr := user.LookupGroup("docker")
	_, rootless := exec.LookPath("dockerd-rootless.sh")
	switch {
	case sockErr == nil && groupErr == nil:
		info.Mode, info.Supported = "rootful", true
		info.Grant = "Adds the runner user to the docker group. Docker's socket runs as root, so jobs gain administrator-equivalent control of this machine"
	case rootless == nil:
		info.Mode = "rootless"
		info.Reason = "Rootless Docker runs per user. Set it up for the runner user with dockerd-rootless-setuptool.sh; no grant is needed afterwards"
	default:
		info.Reason = "Docker Engine is not installed or its socket and docker group are missing"
	}
	return info, nil
}

func (h linuxHost) DockerGroup(a Account, add bool) (bool, error) {
	g, err := user.LookupGroup("docker")
	if err != nil {
		return false, errors.New("the docker group does not exist")
	}
	member := false
	if fresh, ok, _ := h.LookupUser(a.Name); ok {
		for _, id := range fresh.Groups {
			member = member || fmt.Sprint(id) == g.Gid
		}
	}
	switch {
	case add && !member:
		_, err = command(context.Background(), "/usr/sbin/usermod", "-aG", "docker", a.Name)
		return err == nil, err
	case !add && member:
		_, err = command(context.Background(), "/usr/bin/gpasswd", "-d", a.Name, "docker")
		return err == nil, err
	}
	return false, nil
}

// Runtime libraries the .NET-based runner needs, by shared object, with the
// Debian/Ubuntu package that provides each. setfacl comes from acl.
var linuxLibraries = map[string][]string{
	"libicuuc.so":         {"libicu"},
	"libgssapi_krb5.so.2": {"libkrb5-3"},
	"libz.so.1":           {"zlib1g"},
	"libssl.so.3":         {"libssl3t64", "libssl3"},
}

// MissingDependencies names the missing runtime libraries by their package
// family; InstallDependencies resolves them to this release's apt packages.
func (linuxHost) MissingDependencies() ([]string, error) {
	cache, err := exec.Command("/sbin/ldconfig", "-p").Output()
	if err != nil {
		return nil, errors.New("could not read the shared library cache")
	}
	var missing []string
	for so, pkgs := range linuxLibraries {
		if !strings.Contains(string(cache), so) {
			missing = append(missing, pkgs[0])
		}
	}
	if _, err := os.Stat("/usr/bin/setfacl"); err != nil {
		missing = append(missing, "acl")
	}
	sort.Strings(missing)
	if len(missing) > 0 {
		if _, err := os.Stat("/usr/bin/apt-get"); err != nil {
			return missing, fmt.Errorf("install %s with your package manager; automatic installation supports apt-based systems", strings.Join(missing, ", "))
		}
	}
	return missing, nil
}

// aptPackage picks the newest available candidate; libicu has a versioned name.
func aptPackage(family string) (string, error) {
	candidates := []string{family}
	for _, pkgs := range linuxLibraries {
		if pkgs[0] == family {
			candidates = pkgs
		}
	}
	for _, c := range candidates {
		pattern := "^" + regexp.QuoteMeta(c) + "$"
		if c == "libicu" {
			pattern = "^libicu[0-9]+$"
		}
		out, _ := exec.Command("/usr/bin/apt-cache", "search", "--names-only", pattern).Output()
		var names []string
		for _, line := range strings.Split(strings.TrimSpace(string(out)), "\n") {
			if f := strings.Fields(line); len(f) > 0 {
				names = append(names, f[0])
			}
		}
		if len(names) > 0 {
			sort.Strings(names)
			return names[len(names)-1], nil
		}
	}
	return "", fmt.Errorf("no apt package provides %s", family)
}

func (linuxHost) InstallDependencies(ctx context.Context, families []string) error {
	if _, err := command(ctx, "/usr/bin/apt-get", "-o", "DPkg::Lock::Timeout=120", "update"); err != nil {
		return err
	}
	var packages []string
	for _, f := range families {
		name, err := aptPackage(f)
		if err != nil {
			return err
		}
		packages = append(packages, name)
	}
	args := append([]string{"-o", "DPkg::Lock::Timeout=120", "install", "-y", "--no-install-recommends", "--"}, packages...)
	cmd := exec.CommandContext(ctx, "/usr/bin/apt-get", args...)
	cmd.Env = []string{safePath, "DEBIAN_FRONTEND=noninteractive", "LANG=C"}
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("apt-get install failed: %s", tail(string(out), 4))
	}
	return nil
}

func (linuxHost) Stage(ctx context.Context, dir string) error { return stage(ctx, dir) }

func (linuxHost) RunAs(ctx context.Context, a Account, dir string, env []string, name string, args ...string) (string, error) {
	return runAs(ctx, a, dir, env, name, args...)
}

func unitPath(name string) string { return "/etc/systemd/system/" + name + ".service" }

// InstallService writes the same unit upstream svc.sh writes, under this
// manager's own name, then enables and starts it.
func (linuxHost) InstallService(r *Record, a Account) error {
	script, err := copyRunsvc(r, a)
	if err != nil {
		return err
	}
	dir := InstallDir(r.Request.Name)
	unit := fmt.Sprintf(`[Unit]
Description=GitHub Actions Runner (%s) managed by GitHub Runner Manager
After=network-online.target

[Service]
ExecStart=%s
User=%s
WorkingDirectory=%s
KillMode=process
KillSignal=SIGTERM
TimeoutStopSec=5min

[Install]
WantedBy=multi-user.target
`, r.Request.Name, script, a.Name, dir)
	name := ServiceName(r.Request.Name)
	if err := os.WriteFile(unitPath(name), []byte(unit), 0o644); err != nil {
		return err
	}
	ctx := context.Background()
	if _, err := command(ctx, "/usr/bin/systemctl", "daemon-reload"); err != nil {
		return err
	}
	if r.Request.StartAtBoot {
		if _, err := command(ctx, "/usr/bin/systemctl", "enable", name); err != nil {
			return err
		}
	}
	_, err = command(ctx, "/usr/bin/systemctl", "start", name)
	return err
}

func (linuxHost) RemoveService(name string) error {
	if _, err := os.Stat(unitPath(name)); errors.Is(err, os.ErrNotExist) {
		return nil
	}
	ctx := context.Background()
	_, _ = command(ctx, "/usr/bin/systemctl", "disable", "--now", name)
	if err := os.Remove(unitPath(name)); err != nil {
		return err
	}
	_, err := command(ctx, "/usr/bin/systemctl", "daemon-reload")
	return err
}

func (linuxHost) ControlService(name, action string) error {
	if _, err := os.Stat(unitPath(name)); err != nil {
		return errors.New("the runner service is not installed; use repair")
	}
	_, err := command(context.Background(), "/usr/bin/systemctl", action, name)
	return err
}

func (linuxHost) ServiceState(name string) (ServiceState, error) {
	out, err := exec.Command("/usr/bin/systemctl", "show", name, "-p", "LoadState,ActiveState,UnitFileState").Output()
	if err != nil {
		return ServiceState{}, errors.New("systemd is not available")
	}
	s := string(out)
	return ServiceState{
		Installed:   !strings.Contains(s, "LoadState=not-found"),
		Running:     strings.Contains(s, "ActiveState=active"),
		StartAtBoot: strings.Contains(s, "UnitFileState=enabled"),
	}, nil
}

func (linuxHost) Busy(a Account) bool { return busy(a) }

func (linuxHost) Logs(r *Record, lines int) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	out, err := command(ctx, "/usr/bin/journalctl", "--no-pager", "-o", "short-iso", "-n", fmt.Sprint(lines), "-u", ServiceName(r.Request.Name))
	return out + diagTail(r, lines), err
}
