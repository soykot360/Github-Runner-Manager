package runners

import (
	"context"
	"errors"
	"fmt"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
	"html"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"syscall"
	"time"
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

func (darwinHost) UserProblems(ctx context.Context, a Account) []string {
	var problems []string
	out, _ := command(ctx, "/usr/bin/dscl", ".", "-read", "/Users/"+a.Name, "UserShell", "AuthenticationAuthority")
	if m := regexp.MustCompile(`(?m)^UserShell: (\S+)`).FindStringSubmatch(out); m != nil && m[1] != "/usr/bin/false" && m[1] != "/sbin/nologin" && m[1] != "/usr/sbin/nologin" {
		problems = append(problems, "it has the login shell "+m[1])
	}
	if strings.Contains(out, "ShadowHash") {
		problems = append(problems, "it has a password, so it can sign in")
	}
	if os.Geteuid() == 0 {
		if p := sudoProblem(ctx, a.Name); p != "" {
			problems = append(problems, p)
		}
	}
	return problems
}

// SnapshotACL refuses a folder where the account already has an entry: macOS
// ACL entries are ordered, so the manager does not try to rebuild them.
// shortcut: only the top folder is checked; files below with existing entries
// for a fresh runner account are not expected.
func (darwinHost) SnapshotACL(path string, a Account, recursive bool) (ACLSnapshot, error) {
	out, err := exec.Command("/bin/ls", "-led", path).Output()
	if err != nil {
		return ACLSnapshot{}, fmt.Errorf("could not read the permissions of %s", path)
	}
	for _, line := range strings.Split(string(out), "\n") {
		if m := aceLine.FindStringSubmatch(line); m != nil && m[2] == a.Name {
			return ACLSnapshot{}, fmt.Errorf("%s already has an access entry for %s; remove it or pick another folder", path, a.Name)
		}
	}
	return ACLSnapshot{Recursive: recursive}, nil
}

func (darwinHost) Grant(path string, a Account, access string, _ ACLSnapshot) error {
	args := []string{"+a", macACE(a, access), path}
	if access != "traverse" {
		args = append([]string{"-R"}, args...)
	}
	_, err := command(context.Background(), "/bin/chmod", args...)
	return err
}

var aceLine = regexp.MustCompile(`^\s*(\d+): (?:user|group):(\S+) `)

// RestoreACL deletes every ACL entry for a, explicit or inherited, by index,
// so entries for other users stay untouched.
func (darwinHost) RestoreACL(path string, a Account, prior ACLSnapshot) error {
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
	if !prior.Recursive {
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

func (darwinHost) MissingDependencies(*Request) ([]string, error) { return nil, nil }

var errMacRootless = errors.New("rootless Docker for a separate runner account is not supported on macOS")

func (darwinHost) EnableRootless(context.Context, Account) (RootlessState, error) {
	return RootlessState{}, errMacRootless
}
func (darwinHost) DisableRootless(context.Context, Account, RootlessState) error { return nil }

const loginGroup = "ghrm-nologin"
const sshDropIn = "/etc/ssh/sshd_config.d/00-github-runner-manager.conf"
const managedMarker = "# Managed by GitHub Runner Manager. Removed with the last runner that needs it.\n"

// RestrictLogins keeps the manager's group equal to the restricted runner
// users and tells sshd, which launchd starts per connection, to refuse it.
// groupMembers reads `dscl -read GROUP GroupMembership`. A group without
// members prints "No such key: GroupMembership" (exit 0) instead.
func groupMembers(out string) []string {
	rest, ok := strings.CutPrefix(strings.TrimSpace(out), "GroupMembership:")
	if !ok {
		return nil
	}
	return strings.Fields(rest)
}

func (darwinHost) RestrictLogins(ctx context.Context, users []string) error {
	_, groupErr := command(ctx, "/usr/bin/dscl", ".", "-read", "/Groups/"+loginGroup)
	if len(users) == 0 {
		var errs []error
		if data, err := os.ReadFile(sshDropIn); err == nil && strings.HasPrefix(string(data), managedMarker) {
			errs = append(errs, os.Remove(sshDropIn))
		}
		if groupErr == nil {
			_, err := command(ctx, "/usr/sbin/dseditgroup", "-o", "delete", loginGroup)
			errs = append(errs, err)
		}
		return errors.Join(errs...)
	}
	if groupErr != nil {
		id, err := freeServiceID("/Groups", "PrimaryGroupID")
		if err != nil {
			return err
		}
		if _, err := command(ctx, "/usr/sbin/dseditgroup", "-o", "create", "-i", strconv.Itoa(id), "-r", "GitHub runner users without SSH", loginGroup); err != nil {
			return err
		}
	}
	out, _ := command(ctx, "/usr/bin/dscl", ".", "-read", "/Groups/"+loginGroup, "GroupMembership")
	current := groupMembers(out)
	for _, u := range users {
		if !contains(current, u) {
			if _, err := command(ctx, "/usr/sbin/dseditgroup", "-o", "edit", "-a", u, "-t", "user", loginGroup); err != nil {
				return err
			}
		}
	}
	for _, u := range current {
		if !contains(users, u) {
			if _, err := command(ctx, "/usr/sbin/dseditgroup", "-o", "edit", "-d", u, "-t", "user", loginGroup); err != nil {
				return err
			}
		}
	}
	want := managedMarker + "DenyGroups " + loginGroup + "\n"
	if data, err := os.ReadFile(sshDropIn); err == nil && string(data) == want {
		return nil
	} else if err == nil && !strings.HasPrefix(string(data), managedMarker) {
		return fmt.Errorf("%s exists and was not written by this app; nothing was changed", sshDropIn)
	}
	if err := os.MkdirAll(filepath.Dir(sshDropIn), 0o755); err != nil {
		return err
	}
	if err := os.WriteFile(sshDropIn, []byte(want), 0o644); err != nil {
		return err
	}
	if out, err := command(ctx, "/usr/sbin/sshd", "-t"); err != nil && strings.Contains(out, "DenyGroups") {
		_ = os.Remove(sshDropIn)
		return fmt.Errorf("the SSH server rejected the login policy, so it was removed again: %s", tail(out, 3))
	}
	return nil
}

func (darwinHost) RestrictOutbound(_ context.Context, uids []int) error {
	if len(uids) > 0 {
		return errors.New("limiting outbound traffic per runner user is not available on macOS yet")
	}
	return nil
}

func (h darwinHost) Controls(ctx context.Context, r *Record, a Account) []Isolation {
	login := Isolation{Name: "Interactive login", Available: true, Enforced: true, Detail: "No login shell and no password"}
	if p := h.UserProblems(ctx, a); len(p) > 0 {
		login.Enforced, login.Detail = false, strings.Join(p, "; ")
	}
	cs := []Isolation{login}
	if !r.Request.IsRestricted() {
		return cs
	}
	ssh := Isolation{Name: "SSH and SFTP login", Available: true, Enforced: true, Detail: "Remote Login is off"}
	if _, err := command(ctx, "/bin/launchctl", "print", "system/com.openssh.sshd"); err == nil {
		out, err := command(ctx, "/usr/sbin/sshd", "-T", "-C", "user="+a.Name+",host=localhost,addr=127.0.0.1")
		ssh.Enforced = err == nil && regexp.MustCompile(`(?mi)^denygroups .*\b`+loginGroup+`\b`).MatchString(out)
		ssh.Detail = "sshd refuses members of " + loginGroup + ", checked with sshd -T"
		if !ssh.Enforced {
			ssh.Detail = "sshd does not refuse " + a.Name
		}
	}
	return append(cs, ssh,
		Isolation{Name: "Service sandbox", Detail: "macOS offers no supported sandbox for launchd daemons; the runner is limited by its user's file permissions"},
		Isolation{Name: "Outbound network", Detail: "Per-user outbound limits are not available on macOS yet"})
}

func (darwinHost) InstallDependencies(context.Context, []string) error { return nil }

func (darwinHost) Stage(ctx context.Context, dir string, asset runnerpkg.Asset) error {
	return stage(ctx, dir, asset)
}

func (darwinHost) RunAs(ctx context.Context, a Account, dir string, env []string, name string, args ...string) (string, error) {
	return runAs(ctx, a, dir, env, name, args...)
}

// A daemon starts at boot when its plist is in /Library/LaunchDaemons. With
// start at boot off, the same plist is parked in the manager's root-owned
// services folder, from where it can still be started by hand. launchctl
// disable is never used for this: it would also block manual starts.
func bootPlist(name string) string   { return "/Library/LaunchDaemons/" + name + ".plist" }
func parkedPlist(name string) string { return filepath.Join(Base, "services", name+".plist") }

// plistPath is wherever the plist is now; empty when it is not installed.
func plistPath(name string) string {
	for _, p := range []string{bootPlist(name), parkedPlist(name)} {
		if _, err := os.Lstat(p); err == nil {
			return p
		}
	}
	return ""
}

// moveTo puts the plist in the boot or parked location.
func moveTo(name string, boot bool) error {
	from, to := parkedPlist(name), bootPlist(name)
	if !boot {
		from, to = to, from
	}
	if _, err := os.Lstat(to); err == nil {
		return os.Remove(from) // already there; drop a stale copy
	}
	if err := os.MkdirAll(filepath.Dir(to), 0o755); err != nil {
		return err
	}
	return os.Rename(from, to)
}

// serviceLog sits in a root-owned folder outside the runner's folder, so a job
// cannot swap the path for a link. launchd opens it as the job's user and
// exits 78 (EX_CONFIG) when it cannot, so the file is made the user's first.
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
	logFile, err := os.OpenFile(serviceLog(name), os.O_WRONLY|os.O_CREATE|os.O_APPEND|syscall.O_NOFOLLOW, 0o600)
	if err != nil {
		return err
	}
	err = errors.Join(logFile.Chown(a.UID, a.GID), logFile.Chmod(0o600), logFile.Close())
	if err != nil {
		return err
	}
	path, stale := bootPlist(name), parkedPlist(name)
	if !r.Request.StartAtBoot {
		path, stale = stale, path
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	if err := os.WriteFile(path, []byte(plist), 0o644); err != nil {
		return err
	}
	_ = os.Remove(stale)
	ctx := context.Background()
	_, _ = command(ctx, "/bin/launchctl", "enable", "system/"+name) // clears a disable left by an earlier build
	if err := bootout(ctx, "system/"+name); err != nil {
		return err
	}
	if _, err := command(ctx, "/bin/launchctl", "bootstrap", "system", path); err != nil {
		return err
	}
	_, err = command(ctx, "/bin/launchctl", "kickstart", "system/"+name)
	return err
}

func (darwinHost) RemoveService(name string) error {
	if plistPath(name) == "" {
		return nil
	}
	ctx := context.Background()
	if err := bootout(ctx, "system/"+name); err != nil {
		return err
	}
	_, _ = command(ctx, "/bin/launchctl", "enable", "system/"+name)
	_ = os.Remove(serviceLog(name))
	var errs []error
	for _, p := range []string{bootPlist(name), parkedPlist(name)} {
		if err := os.Remove(p); err != nil && !errors.Is(err, os.ErrNotExist) {
			errs = append(errs, err)
		}
	}
	return errors.Join(errs...)
}

// ControlService keeps running state and boot behavior independent: start and
// stop never move the plist, enable and disable never start or stop.
// bootout unloads a launchd job and waits until launchd has removed it:
// bootout returns while the job still exits, and a start in that window
// kickstarts a job that then disappears.
func bootout(ctx context.Context, target string) error {
	_, _ = command(ctx, "/bin/launchctl", "bootout", target)
	for range 120 {
		if _, err := command(ctx, "/bin/launchctl", "print", target); err != nil {
			return nil
		}
		time.Sleep(250 * time.Millisecond)
	}
	return errors.New("the runner service did not stop within 30 seconds")
}

func (darwinHost) ControlService(name, action string) error {
	path := plistPath(name)
	if path == "" {
		return errors.New("the runner service is not installed; use repair")
	}
	ctx := context.Background()
	target := "system/" + name
	switch action {
	case "start", "restart":
		if action == "restart" {
			if err := bootout(ctx, target); err != nil {
				return err
			}
		}
		if _, err := command(ctx, "/bin/launchctl", "print", target); err != nil {
			if _, err := command(ctx, "/bin/launchctl", "bootstrap", "system", path); err != nil {
				return err
			}
		}
		_, err := command(ctx, "/bin/launchctl", "kickstart", target)
		return err
	case "stop":
		return bootout(ctx, target)
	case "enable", "disable":
		return moveTo(name, action == "enable")
	}
	return errors.New("unknown service action")
}

func (darwinHost) ServiceState(name string) (ServiceState, error) {
	st := ServiceState{Installed: plistPath(name) != ""}
	out, _ := exec.Command("/bin/launchctl", "print", "system/"+name).Output()
	st.Running = strings.Contains(string(out), "state = running")
	_, err := os.Lstat(bootPlist(name))
	st.StartAtBoot = err == nil
	return st, nil
}

func (darwinHost) Busy(r *Record, a Account) (bool, error) { return busy(r, a) }

func (darwinHost) Logs(r *Record, lines int) (string, error) {
	data, err := os.ReadFile(serviceLog(ServiceName(r.Request.Name)))
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return "", err
	}
	return "--- service.log ---\n" + lastLines(string(data), lines) + diagTail(r, lines), nil
}

// ReleaseRights: the manager adds no OS rights here; group membership, ACLs,
// rootless Docker and login and outbound policies are released per peer.
func (darwinHost) ReleaseRights(Account) error { return nil }
