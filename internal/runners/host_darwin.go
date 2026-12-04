package runners

import (
	"context"
	"errors"
	"fmt"
	"html"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
)

// NativeHost returns the host implementation for this operating system.
func NativeHost() Host { return darwinHost{} }

type darwinHost struct{}

func (darwinHost) OS() string { return "darwin" }

func (darwinHost) LookupUser(name string) (Account, bool, error) {
	return lookupAccount(name, "admin", "wheel")
}

// freeServiceID finds an unused id in the hidden service-account range.
func freeServiceID(kind, attr string) (int, error) {
	out, err := exec.Command("/usr/bin/dscl", ".", "-list", kind, attr).Output()
	if err != nil {
		return 0, err
	}
	used := map[int]bool{}
	for _, line := range strings.Split(string(out), "\n") {
		if f := strings.Fields(line); len(f) == 2 {
			n, _ := strconv.Atoi(f[1])
			used[n] = true
		}
	}
	for id := 450; id < 500; id++ {
		if !used[id] {
			return id, nil
		}
	}
	return 0, errors.New("no free service account id between 450 and 499")
}

func (h darwinHost) CreateUser(name, home string) (Account, error) {
	ctx := context.Background()
	uid, err := freeServiceID("/Users", "UniqueID")
	if err != nil {
		return Account{}, err
	}
	gid, err := freeServiceID("/Groups", "PrimaryGroupID")
	if err != nil {
		return Account{}, err
	}
	if _, err := command(ctx, "/usr/sbin/dseditgroup", "-o", "create", "-i", strconv.Itoa(gid), "-r", "GitHub runner "+name, name); err != nil {
		return Account{}, fmt.Errorf("could not create group %s: %w", name, err)
	}
	path := "/Users/" + name
	for _, kv := range [][2]string{{"UniqueID", strconv.Itoa(uid)}, {"PrimaryGroupID", strconv.Itoa(gid)}, {"UserShell", "/usr/bin/false"},
		{"NFSHomeDirectory", home}, {"RealName", "GitHub Actions runner " + name}, {"IsHidden", "1"}, {"Password", "*"}} {
		if _, err := command(ctx, "/usr/bin/dscl", ".", "-create", path, kv[0], kv[1]); err != nil {
			_, _ = command(ctx, "/usr/bin/dscl", ".", "-delete", path)
			_, _ = command(ctx, "/usr/sbin/dseditgroup", "-o", "delete", name)
			return Account{}, fmt.Errorf("could not create user %s: %w", name, err)
		}
	}
	if err := os.MkdirAll(home, 0o700); err != nil {
		return Account{}, err
	}
	if err := os.Chown(home, uid, gid); err != nil {
		return Account{}, err
	}
	a, _, err := h.LookupUser(name)
	return a, err
}

func (darwinHost) DeleteUser(a Account) error {
	if !strings.HasPrefix(a.Home, Base+"/home/") {
		return fmt.Errorf("refusing to delete %s: its home is not one the manager created", a.Name)
	}
	ctx := context.Background()
	if _, err := command(ctx, "/usr/bin/dscl", ".", "-delete", "/Users/"+a.Name); err != nil {
		return err
	}
	_, _ = command(ctx, "/usr/sbin/dseditgroup", "-o", "delete", a.Name)
	return os.RemoveAll(a.Home)
}

func macACE(a Account, access string) string {
	perms := map[string]string{
		ReadOnly:   "list,search,readattr,readextattr,readsecurity,read,execute,file_inherit,directory_inherit",
		ReadWrite:  "list,search,add_file,add_subdirectory,delete_child,readattr,writeattr,readextattr,writeextattr,readsecurity,read,write,append,execute,delete,file_inherit,directory_inherit",
		"traverse": "search",
	}[access]
	return "user:" + a.Name + " allow " + perms
}

func (darwinHost) Grant(path string, a Account, access string) error {
	args := []string{"+a", macACE(a, access), path}
	if access != "traverse" {
		args = append([]string{"-R"}, args...)
	}
	_, err := command(context.Background(), "/bin/chmod", args...)
	return err
}

var aceLine = regexp.MustCompile(`^\s*(\d+): (?:user|group):(\S+) `)

// Revoke deletes every ACL entry for a, explicit or inherited, by index, so
// entries for other users stay untouched.
func (darwinHost) Revoke(path string, a Account, access string) error {
	if _, err := os.Stat(path); errors.Is(err, os.ErrNotExist) {
		return nil
	}
	revoke := func(p string) error {
		out, err := exec.Command("/bin/ls", "-led", p).Output()
		if err != nil {
			return nil
		}
		var indexes []int
		for _, line := range strings.Split(string(out), "\n") {
			if m := aceLine.FindStringSubmatch(line); m != nil && m[2] == a.Name {
				n, _ := strconv.Atoi(m[1])
				indexes = append(indexes, n)
			}
		}
		for i := len(indexes) - 1; i >= 0; i-- {
			if _, err := command(context.Background(), "/bin/chmod", "-a#", strconv.Itoa(indexes[i]), p); err != nil {
				return err
			}
		}
		return nil
	}
	if access == "traverse" {
		return revoke(path)
	}
	return filepath.WalkDir(path, func(p string, _ os.DirEntry, err error) error {
		if err != nil {
			return err
		}
		return revoke(p)
	})
}

func (darwinHost) CanAccess(ctx context.Context, a Account, path, mode string) bool {
	return canAccess(ctx, a, path, mode)
}

func (darwinHost) Docker() (DockerInfo, error) {
	_, err := exec.LookPath("docker")
	return DockerInfo{Installed: err == nil, Mode: "desktop", Supported: false,
		Reason: "Docker Desktop's socket belongs to the signed-in user and cannot be shared with a separate runner account"}, nil
}

func (darwinHost) DockerGroup(Account, bool) (bool, error) {
	return false, errors.New("Docker access for a separate runner account is not supported on macOS")
}

func (darwinHost) MissingDependencies() ([]string, error) { return nil, nil }

func (darwinHost) InstallDependencies(context.Context, []string) error { return nil }

func (darwinHost) Stage(ctx context.Context, dir string) error { return stage(ctx, dir) }

func (darwinHost) RunAs(ctx context.Context, a Account, dir string, env []string, name string, args ...string) (string, error) {
	return runAs(ctx, a, dir, env, name, args...)
}

func plistPath(name string) string { return "/Library/LaunchDaemons/" + name + ".plist" }

// serviceLog is root-owned, outside the runner's folder, so launchd never
// opens a path a job controls.
const serviceLogDir = "/Library/Logs/github-runner-manager"

func serviceLog(name string) string { return filepath.Join(serviceLogDir, name+".log") }

// InstallService writes upstream's launchd definition as a system daemon that
// runs as the runner user, so it works without anyone signed in.
func (darwinHost) InstallService(r *Record, a Account) error {
	script, err := copyRunsvc(r, a)
	if err != nil {
		return err
	}
	dir := InstallDir(r.Request.Name)
	name := ServiceName(r.Request.Name)
	esc := html.EscapeString
	plist := fmt.Sprintf(`<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>%s</string>
  <key>ProgramArguments</key><array><string>%s</string></array>
  <key>UserName</key><string>%s</string>
  <key>GroupName</key><string>%s</string>
  <key>WorkingDirectory</key><string>%s</string>
  <key>RunAtLoad</key><true/>
  <key>StandardOutPath</key><string>%s</string>
  <key>StandardErrorPath</key><string>%s</string>
  <key>EnvironmentVariables</key><dict><key>ACTIONS_RUNNER_SVC</key><string>1</string></dict>
  <key>ProcessType</key><string>Interactive</string>
  <key>SessionCreate</key><true/>
</dict>
</plist>
`, esc(name), esc(script), esc(a.Name), esc(a.Name), esc(dir), esc(serviceLog(name)), esc(serviceLog(name)))
	if err := os.MkdirAll(serviceLogDir, 0o755); err != nil {
		return err
	}
	if err := os.WriteFile(plistPath(name), []byte(plist), 0o644); err != nil {
		return err
	}
	ctx := context.Background()
	verb := "enable"
	if !r.Request.StartAtBoot {
		verb = "disable"
	}
	if _, err := command(ctx, "/bin/launchctl", verb, "system/"+name); err != nil {
		return err
	}
	_, _ = command(ctx, "/bin/launchctl", "bootout", "system/"+name)
	if _, err := command(ctx, "/bin/launchctl", "bootstrap", "system", plistPath(name)); err != nil && r.Request.StartAtBoot {
		return err
	}
	_, err = command(ctx, "/bin/launchctl", "kickstart", "system/"+name)
	return err
}

func (darwinHost) RemoveService(name string) error {
	if _, err := os.Stat(plistPath(name)); errors.Is(err, os.ErrNotExist) {
		return nil
	}
	ctx := context.Background()
	_, _ = command(ctx, "/bin/launchctl", "bootout", "system/"+name)
	_, _ = command(ctx, "/bin/launchctl", "enable", "system/"+name)
	_ = os.Remove(serviceLog(name))
	return os.Remove(plistPath(name))
}

func (h darwinHost) ControlService(name, action string) error {
	if _, err := os.Stat(plistPath(name)); err != nil {
		return errors.New("the runner service is not installed; use repair")
	}
	ctx := context.Background()
	target := "system/" + name
	switch action {
	case "start", "restart":
		if action == "restart" {
			_, _ = command(ctx, "/bin/launchctl", "bootout", target)
		}
		// A disabled daemon cannot be bootstrapped; enabling only for this start
		// would change boot behavior, so explain instead.
		if st, _ := h.ServiceState(name); !st.StartAtBoot {
			return errors.New("this runner is set not to start at boot, which launchd treats as disabled; enable it first")
		}
		_, _ = command(ctx, "/bin/launchctl", "bootstrap", "system", plistPath(name))
		_, err := command(ctx, "/bin/launchctl", "kickstart", target)
		return err
	case "stop":
		_, err := command(ctx, "/bin/launchctl", "bootout", target)
		return err
	default: // enable, disable
		_, err := command(ctx, "/bin/launchctl", action, target)
		return err
	}
}

func (darwinHost) ServiceState(name string) (ServiceState, error) {
	_, installed := os.Stat(plistPath(name))
	st := ServiceState{Installed: installed == nil}
	out, _ := exec.Command("/bin/launchctl", "print", "system/"+name).Output()
	st.Running = strings.Contains(string(out), "state = running")
	disabled, _ := exec.Command("/bin/launchctl", "print-disabled", "system").Output()
	st.StartAtBoot = st.Installed && !strings.Contains(string(disabled), `"`+name+`" => disabled`) &&
		!strings.Contains(string(disabled), `"`+name+`" => true`)
	return st, nil
}

func (darwinHost) Busy(a Account) bool { return busy(a) }

func (darwinHost) Logs(r *Record, lines int) (string, error) {
	data, err := os.ReadFile(serviceLog(ServiceName(r.Request.Name)))
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return "", err
	}
	return "--- service.log ---\n" + lastLines(string(data), lines) + diagTail(r, lines), nil
}
