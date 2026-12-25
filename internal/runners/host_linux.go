package runners

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strconv"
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
	uid, err := unusedUID(context.Background())
	if err != nil {
		return Account{}, err
	}
	if _, err := command(context.Background(), "/usr/sbin/useradd", "--system", "--uid", strconv.Itoa(uid), "--user-group", "--create-home",
		"--home-dir", home, "--shell", "/usr/sbin/nologin", "--comment", "GitHub Actions runner", name); err != nil {
		return Account{}, fmt.Errorf("could not create user %s: %w", name, err)
	}
	if err := os.Chmod(home, 0o700); err != nil {
		return Account{}, err
	}
	a, _, err := h.LookupUser(name)
	return a, err
}

// unusedUID picks a system user ID. useradd starts at 999, which database images also use for their own user:
// jobs would then share an ID with those containers and could signal their processes and read their files.
func unusedUID(ctx context.Context) (int, error) {
	for uid := 899; uid >= 500; uid-- {
		id := strconv.Itoa(uid)
		_, user := command(ctx, "/usr/bin/getent", "passwd", id)
		_, group := command(ctx, "/usr/bin/getent", "group", id)
		_, process := command(ctx, "/usr/bin/pgrep", "-u", id)
		if user != nil && group != nil && process != nil { // each fails when it finds nothing
			return uid, nil
		}
	}
	return 0, errors.New("no user ID from 500 to 899 is free for the runner user")
}

// processesOf makes pgrep and pkill match a user's processes, but not those of containers whose user has the same ID.
func processesOf(a Account) []string {
	return []string{"-u", strconv.Itoa(a.UID), "--ns", strconv.Itoa(os.Getpid()), "--nslist", "pid"}
}

func (linuxHost) DeleteUser(a Account) error {
	if !strings.HasPrefix(a.Home, Base+"/home/") {
		return fmt.Errorf("refusing to delete %s: its home is not one the manager created", a.Name)
	}
	ctx := context.Background()
	_, _ = command(ctx, "/usr/bin/loginctl", "terminate-user", a.Name) // leftover user services would block userdel
	_, _ = command(ctx, "/usr/bin/pkill", append([]string{"-KILL"}, processesOf(a)...)...)
	if _, err := command(ctx, "/usr/sbin/userdel", "--remove", a.Name); err != nil {
		return err
	}
	return os.RemoveAll(a.Home)
}

var nonLoginShells = map[string]bool{"/usr/sbin/nologin": true, "/sbin/nologin": true, "/bin/false": true, "/usr/bin/false": true}

func (linuxHost) UserProblems(ctx context.Context, a Account) []string {
	var problems []string
	if out, err := command(ctx, "/usr/bin/getent", "passwd", a.Name); err == nil {
		if f := strings.Split(strings.TrimSpace(out), ":"); len(f) == 7 && !nonLoginShells[f[6]] {
			problems = append(problems, "it has the login shell "+f[6])
		}
	}
	if os.Geteuid() != 0 {
		return problems // the password state and sudo rules are checked again with administrator rights
	}
	if out, err := command(ctx, "/usr/bin/passwd", "-S", a.Name); err == nil {
		switch f := strings.Fields(out); {
		case len(f) > 1 && f[1] == "P":
			problems = append(problems, "it has a password, so it can sign in")
		case len(f) > 1 && f[1] == "NP":
			problems = append(problems, "it has an empty password")
		}
	} else {
		problems = append(problems, "its password state could not be read")
	}
	if p := sudoProblem(ctx, a.Name); p != "" {
		problems = append(problems, p)
	}
	return problems
}

func aclPerm(access string) string {
	return map[string]string{ReadOnly: "rX", ReadWrite: "rwX", "traverse": "--x"}[access]
}

func setfacl(args ...string) error {
	_, err := command(context.Background(), "/usr/bin/setfacl", args...)
	return err
}

// getfacl reads ACLs without following links (-P) and with absolute paths.
func getfacl(path string, recursive bool) (string, error) {
	args := []string{"-p", "-P"}
	if recursive {
		args = append(args, "-R")
	}
	return command(context.Background(), "/usr/bin/getfacl", append(args, "--", path)...)
}

type aclFile struct {
	ACLRecord
	named, namedDefault bool // entries for other users or groups exist
	conflict            string
}

// parseACLs reads getfacl output into per-file state for one account.
func parseACLs(out, name string) []aclFile {
	var files []aclFile
	for _, block := range strings.Split(out, "\n\n") {
		var f aclFile
		for _, line := range strings.Split(block, "\n") {
			entry, comment, _ := strings.Cut(line, "\t")
			switch {
			case strings.HasPrefix(line, "# file: "):
				f.Path = unescapeACLPath(strings.TrimPrefix(line, "# file: "))
			case strings.HasPrefix(line, "#") || entry == "":
			case strings.HasPrefix(entry, "mask::"):
				f.Mask = strings.TrimPrefix(entry, "mask::")
			case strings.HasPrefix(entry, "default:mask::"):
				f.DefaultMask, f.HasDefault = strings.TrimPrefix(entry, "default:mask::"), true
			case strings.HasPrefix(entry, "user:"+name+":"):
				f.Access = strings.TrimPrefix(entry, "user:"+name+":")
			case strings.HasPrefix(entry, "default:user:"+name+":"):
				f.Default, f.HasDefault = strings.TrimPrefix(entry, "default:user:"+name+":"), true
			default:
				def := strings.HasPrefix(entry, "default:")
				f.HasDefault = f.HasDefault || def
				parts := strings.Split(strings.TrimPrefix(entry, "default:"), ":")
				if len(parts) == 3 && parts[1] != "" && (parts[0] == "user" || parts[0] == "group") {
					if def {
						f.namedDefault = true
					} else {
						f.named = true
					}
				}
				if strings.Contains(comment, "#effective:") {
					f.conflict = entry
				}
			}
		}
		if f.Path != "" {
			files = append(files, f)
		}
	}
	return files
}

// unescapeACLPath undoes getfacl's octal escapes such as \040.
func unescapeACLPath(s string) string {
	var b strings.Builder
	for i := 0; i < len(s); i++ {
		if s[i] == '\\' && i+4 <= len(s) {
			if n, err := strconv.ParseUint(s[i+1:i+4], 8, 8); err == nil {
				b.WriteByte(byte(n))
				i += 3
				continue
			}
		}
		b.WriteByte(s[i])
	}
	return b.String()
}

// SnapshotACL records the account's entries and every mask under path. It
// refuses when an existing entry is limited by its mask: adding an entry
// recalculates the mask and would widen that entry's effective access.
func (linuxHost) SnapshotACL(path string, a Account, recursive bool) (ACLSnapshot, error) {
	out, err := getfacl(path, recursive)
	if err != nil {
		return ACLSnapshot{}, fmt.Errorf("could not read the permissions of %s: %w", path, err)
	}
	snap := ACLSnapshot{Recursive: recursive}
	for _, f := range parseACLs(out, a.Name) {
		if f.conflict != "" {
			return ACLSnapshot{}, fmt.Errorf("%s has the entry %s, which its ACL mask limits; granting access would recalculate the mask and widen it. Adjust that entry or pick another folder", f.Path, f.conflict)
		}
		if f.Access != "" || f.Default != "" || f.Mask != "" || f.HasDefault {
			snap.Files = append(snap.Files, f.ACLRecord)
		}
	}
	return snap, nil
}

func (linuxHost) Grant(path string, a Account, access string, prior ACLSnapshot) error {
	perm, who := aclPerm(access), "u:"+a.Name+":"
	if access == "traverse" {
		for _, f := range prior.Files {
			if f.Path == path {
				perm = unionPerm(f.Access, perm)
			}
		}
		return setfacl("-m", who+perm, "--", path)
	}
	if err := setfacl("-R", "-P", "-m", who+perm, "--", path); err != nil {
		return err
	}
	// Default ACLs make new files and folders inherit the grant; they only exist on folders.
	if err := walkDirs(path, func(dir string) error { return setfacl("-d", "-m", who+perm, "--", dir) }); err != nil {
		return err
	}
	for _, f := range prior.Files { // never take away access the account already had
		if f.Access != "" {
			if err := setfacl("-m", who+unionPerm(f.Access, perm), "--", f.Path); err != nil {
				return err
			}
		}
		if f.Default != "" {
			if err := setfacl("-d", "-m", who+unionPerm(f.Default, perm), "--", f.Path); err != nil {
				return err
			}
		}
	}
	return nil
}

// RestoreACL removes the account's entries, puts back its original entries and
// masks, and drops masks or default ACLs that only the grant had created.
func (linuxHost) RestoreACL(path string, a Account, prior ACLSnapshot) error {
	if _, err := os.Lstat(path); errors.Is(err, os.ErrNotExist) {
		return nil
	}
	who := "u:" + a.Name
	if !prior.Recursive {
		if err := setfacl("-x", who, "--", path); err != nil {
			return err
		}
	} else {
		if err := setfacl("-R", "-P", "-x", who, "--", path); err != nil {
			return err
		}
		if err := walkDirs(path, func(dir string) error { return setfacl("-d", "-x", who, "--", dir) }); err != nil {
			return err
		}
	}
	before := map[string]ACLRecord{}
	for _, f := range prior.Files {
		before[f.Path] = f
		var err error
		if f.Access != "" {
			err = errors.Join(err, setfacl("-m", who+":"+f.Access, "--", f.Path))
		}
		if f.Default != "" {
			err = errors.Join(err, setfacl("-d", "-m", who+":"+f.Default, "--", f.Path))
		}
		if f.Mask != "" {
			err = errors.Join(err, setfacl("-m", "m::"+f.Mask, "--", f.Path))
		}
		if f.DefaultMask != "" {
			err = errors.Join(err, setfacl("-d", "-m", "m::"+f.DefaultMask, "--", f.Path))
		}
		if err != nil && !errors.Is(err, os.ErrNotExist) {
			return err
		}
	}
	out, err := getfacl(path, prior.Recursive)
	if err != nil {
		return err
	}
	// Drop a mask or default ACL the grant created and nothing uses any more.
	for _, f := range parseACLs(out, a.Name) {
		was := before[f.Path]
		if f.Mask != "" && was.Mask == "" && !f.named {
			if err := setfacl("-x", "m::", "--", f.Path); err != nil {
				return err
			}
		}
		if f.HasDefault && !was.HasDefault && !f.namedDefault {
			if err := setfacl("-k", "--", f.Path); err != nil {
				return err
			}
		}
	}
	return nil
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
	_, rootlessErr := os.Stat(rootlessTool)
	info.Rootless = rootlessErr == nil
	switch {
	case sockErr == nil && groupErr == nil:
		info.Mode, info.Supported = "rootful", true
		info.Grant = "Adds the runner user to the docker group. Docker's socket runs as root, so jobs gain administrator-equivalent control of this machine"
	case info.Rootless:
		info.Mode = "rootless"
		info.Reason = "Only rootless Docker is installed"
	default:
		info.Reason = "Docker Engine is not installed or its socket and docker group are missing"
	}
	if !info.Rootless {
		info.RootlessReason = "Rootless Docker needs Docker Engine from Docker's packages, including docker-ce-rootless-extras; Ubuntu's docker.io package does not include the rootless tools"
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

const (
	rootlessTool   = "/usr/bin/dockerd-rootless-setuptool.sh"
	appArmorFile   = "/etc/apparmor.d/github-runner-manager-rootlesskit"
	managedMarker  = "# Managed by GitHub Runner Manager. Removed with the last runner that needs it.\n"
	loginGroup     = "ghrm-nologin"
	sshDropIn      = "/etc/ssh/sshd_config.d/00-github-runner-manager.conf"
	nftTable       = "github_runner_manager"
	outboundRules  = "/etc/github-runner-manager/outbound.nft"
	outboundUnit   = "io.github.soykot360.runner-outbound"
	subIDBlockSize = 65536
)

func userBus(a Account) []string {
	run := fmt.Sprintf("/run/user/%d", a.UID)
	return []string{"XDG_RUNTIME_DIR=" + run, "DBUS_SESSION_BUS_ADDRESS=unix:path=" + run + "/bus"}
}

func rootlessHost(a Account) string {
	return fmt.Sprintf("DOCKER_HOST=unix:///run/user/%d/docker.sock", a.UID)
}

// EnableRootless runs Docker's own setup tool as the runner user, after giving
// the user a subordinate ID range and lingering user services.
func (linuxHost) EnableRootless(ctx context.Context, a Account) (RootlessState, error) {
	var done RootlessState
	if _, err := os.Stat(rootlessTool); err != nil {
		return done, errors.New("rootless Docker needs Docker Engine from Docker's packages, including docker-ce-rootless-extras; Ubuntu's docker.io package does not include the rootless tools")
	}
	if !hasSubIDs(a) {
		start, err := freeSubIDs()
		if err != nil {
			return done, err
		}
		r := fmt.Sprintf("%d-%d", start, start+subIDBlockSize-1)
		if _, err := command(ctx, "/usr/sbin/usermod", "--add-subuids", r, "--add-subgids", r, a.Name); err != nil {
			return done, err
		}
		done.SubIDs = r
	}
	// Before linger starts the user's systemd, so its bus and Docker start with these folders.
	if out, err := pinUserDirs(ctx, a); err != nil {
		return done, fmt.Errorf("could not configure rootless Docker for %s: %s", a.Name, failure(out, err))
	}
	if out, _ := command(ctx, "/usr/bin/loginctl", "show-user", a.Name, "-p", "Linger"); !strings.Contains(out, "Linger=yes") {
		if _, err := command(ctx, "/usr/bin/loginctl", "enable-linger", a.Name); err != nil {
			return done, err
		}
		done.Linger = true
	}
	bus := fmt.Sprintf("/run/user/%d/bus", a.UID)
	for i := 0; i < 60 && !exists(bus); i++ {
		time.Sleep(500 * time.Millisecond)
	}
	if restrictedUserNS() {
		if err := rootlesskitProfile(ctx); err != nil {
			return done, err
		}
	}
	// Already set up for another runner of this user: leave its daemon, and the jobs using it, alone.
	if !exists(filepath.Join(a.Home, ".config", "systemd", "user", "docker.service")) {
		// A user manager that was already running reads the pinned folders only after a reload.
		if out, err := runAs(ctx, a, a.Home, userBus(a), "/usr/bin/systemctl", "--user", "daemon-reload"); err != nil {
			return done, fmt.Errorf("could not reload the user services of %s: %s", a.Name, tail(out, 4))
		}
		if out, err := runAs(ctx, a, a.Home, userBus(a), rootlessTool, "install"); err != nil {
			return done, fmt.Errorf("Docker's rootless setup failed: %s", tail(out, 6))
		}
	} else if out, err := runAs(ctx, a, a.Home, userBus(a), "/bin/sh", "-c", "systemctl --user daemon-reload && systemctl --user start docker.service"); err != nil {
		return done, fmt.Errorf("could not start rootless Docker for %s: %s", a.Name, tail(out, 4))
	}
	var err error
	for i := 0; i < 30; i++ {
		if _, err = runAs(ctx, a, "/", []string{rootlessHost(a)}, "/usr/bin/docker", "info", "--format", "{{.SecurityOptions}}"); err == nil {
			return done, nil
		}
		time.Sleep(time.Second)
	}
	return done, fmt.Errorf("rootless Docker did not start for %s: %w", a.Name, err)
}

// DisableRootless stops the user's Docker daemon and deletes its data as that
// user, then undoes what EnableRootless changed.
func (linuxHost) DisableRootless(ctx context.Context, a Account, undo RootlessState) error {
	var errs []error
	// Each part is skipped once done, so a removal retried after a failure finishes.
	if exists(rootlessTool) && exists(filepath.Join(a.Home, ".config", "systemd", "user", "docker.service")) {
		if out, err := runAs(ctx, a, a.Home, userBus(a), rootlessTool, "uninstall"); err != nil {
			errs = append(errs, fmt.Errorf("Docker's rootless uninstall failed: %s", tail(out, 4)))
		}
	}
	for _, unit := range pinnedUnits {
		if drop := userDropIn(a, unit); exists(drop) {
			if out, err := runAs(ctx, a, a.Home, nil, "/bin/rm", "-f", "--", drop); err != nil {
				errs = append(errs, fmt.Errorf("could not delete %s: %s", drop, failure(out, err)))
			}
		}
	}
	if data := filepath.Join(a.Home, ".local", "share", "docker"); exists(data) && exists("/usr/bin/rootlesskit") {
		// Image layers belong to subordinate IDs; rootlesskit maps them back so the user can delete them.
		if out, err := runAs(ctx, a, a.Home, userBus(a), "/usr/bin/rootlesskit", "rm", "-rf", data); err != nil {
			errs = append(errs, fmt.Errorf("could not delete the rootless Docker data: %s", tail(out, 2)))
		}
	}
	if undo.Linger {
		_, err := command(ctx, "/usr/bin/loginctl", "disable-linger", a.Name)
		errs = append(errs, err)
	}
	// No runner of this user is left, so its remaining user services can go;
	// usermod refuses to change the ID ranges of a user who still has processes.
	_, _ = command(ctx, "/usr/bin/loginctl", "terminate-user", a.Name)
	for range 20 { // SIGKILL is not instant: wait until the user has no process left
		_, _ = command(ctx, "/usr/bin/pkill", append([]string{"-KILL"}, processesOf(a)...)...)
		if _, err := command(ctx, "/usr/bin/pgrep", processesOf(a)...); err != nil {
			break
		}
		time.Sleep(500 * time.Millisecond)
	}
	if undo.SubIDs != "" {
		_, err := command(ctx, "/usr/sbin/usermod", "--del-subuids", undo.SubIDs, "--del-subgids", undo.SubIDs, a.Name)
		errs = append(errs, err)
	}
	if managedFile(appArmorFile) && !rootlessInUse(a) {
		_, _ = command(ctx, "/usr/sbin/apparmor_parser", "-R", appArmorFile)
		errs = append(errs, os.Remove(appArmorFile))
	}
	return errors.Join(errs...)
}

// pinnedUnits are the user services that must use the user's own folders:
// Docker, and the session bus runc reaches it through (dbus-daemon, or
// dbus-broker, which Ubuntu's dbus updates install and which exits when its
// runtime folder belongs to someone else).
var pinnedUnits = []string{"docker.service", "dbus.service", "dbus-broker.service"}

func userDropIn(a Account, unit string) string {
	return filepath.Join(a.Home, ".config", "systemd", "user", unit+".d", "github-runner-manager.conf")
}

// pinUserDirs makes the user's Docker daemon and session bus use only this
// user's folders. systemd gives user services the XDG variables a host sets
// for everyone in /etc/environment; GitHub's images point them at their own
// user, whose daemon.json and runtime folder the runner's services would then
// use. Written as the user, in the user's home.
func pinUserDirs(ctx context.Context, a Account) (string, error) {
	if strings.ContainsAny(a.Home, "\"\\\n") {
		return "", fmt.Errorf("the home folder %q cannot be written into a systemd unit", a.Home)
	}
	home := strings.ReplaceAll(a.Home, "%", "%%")
	unit := fmt.Sprintf("[Service]\nEnvironment=\"XDG_RUNTIME_DIR=/run/user/%d\" \"XDG_CONFIG_HOME=%s/.config\" \"XDG_DATA_HOME=%s/.local/share\" \"XDG_CACHE_HOME=%s/.cache\" \"XDG_STATE_HOME=%s/.local/state\"\n",
		a.UID, home, home, home, home)
	for _, name := range pinnedUnits {
		if out, err := runAs(ctx, a, a.Home, nil, "/bin/sh", "-c", `umask 077 && mkdir -p "$(dirname "$1")" && printf '%s' "$2" > "$1"`, "sh", userDropIn(a, name), unit); err != nil {
			return out, err
		}
	}
	return "", nil
}

// rootlessInUse reports whether another managed account still runs rootless Docker.
func rootlessInUse(except Account) bool {
	matches, _ := filepath.Glob(filepath.Join(Base, "home", "*", ".config", "systemd", "user", "docker.service"))
	for _, m := range matches {
		if !strings.HasPrefix(m, except.Home+"/") {
			return true
		}
	}
	return false
}

// rootlesskitProfile lets rootlesskit create user namespaces where Ubuntu
// 23.10+ allows that only to profiled programs. Ubuntu 24.04+ ships its own
// profile; a second one for the same path conflicts, and the kernel then
// denies the namespace, so ours is added only when no other exists.
func rootlesskitProfile(ctx context.Context) error {
	if otherRootlesskitProfile(filepath.Dir(appArmorFile), appArmorFile) {
		if !managedFile(appArmorFile) {
			return nil
		}
		_, _ = command(ctx, "/usr/sbin/apparmor_parser", "-R", appArmorFile) // left by an earlier build
		return os.Remove(appArmorFile)
	}
	if exists(appArmorFile) {
		return nil
	}
	profile := managedMarker + "abi <abi/4.0>,\ninclude <tunables/global>\n\"/usr/bin/rootlesskit\" flags=(unconfined) {\n  userns,\n  include if exists <local/usr.bin.rootlesskit>\n}\n"
	if err := os.WriteFile(appArmorFile, []byte(profile), 0o644); err != nil {
		return err
	}
	_, err := command(ctx, "/usr/sbin/apparmor_parser", "-r", appArmorFile)
	return err
}

// otherRootlesskitProfile reports a profile in dir, other than ours, that lets
// rootlesskit create user namespaces.
func otherRootlesskitProfile(dir, ours string) bool {
	entries, _ := os.ReadDir(dir)
	for _, e := range entries {
		p := filepath.Join(dir, e.Name())
		if !e.Type().IsRegular() || p == ours {
			continue
		}
		if data, err := os.ReadFile(p); err == nil && strings.Contains(string(data), "rootlesskit") && strings.Contains(string(data), "userns") {
			return true
		}
	}
	return false
}

func restrictedUserNS() bool {
	data, err := os.ReadFile("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
	return err == nil && strings.TrimSpace(string(data)) == "1"
}

func exists(p string) bool { _, err := os.Stat(p); return err == nil }

func managedFile(p string) bool {
	data, err := os.ReadFile(p)
	return err == nil && strings.HasPrefix(string(data), managedMarker)
}

func hasSubIDs(a Account) bool {
	for _, f := range []string{"/etc/subuid", "/etc/subgid"} {
		data, _ := os.ReadFile(f)
		found := false
		for _, line := range strings.Split(string(data), "\n") {
			found = found || strings.HasPrefix(line, a.Name+":") || strings.HasPrefix(line, fmt.Sprint(a.UID)+":")
		}
		if !found {
			return false
		}
	}
	return true
}

// freeSubIDs returns the start of an unused block above every existing range.
func freeSubIDs() (int, error) {
	end := 100000
	for _, f := range []string{"/etc/subuid", "/etc/subgid"} {
		data, err := os.ReadFile(f)
		if err != nil && !errors.Is(err, os.ErrNotExist) {
			return 0, err
		}
		for _, line := range strings.Split(string(data), "\n") {
			if p := strings.Split(line, ":"); len(p) == 3 {
				start, err1 := strconv.Atoi(p[1])
				count, err2 := strconv.Atoi(p[2])
				if err1 == nil && err2 == nil {
					end = max(end, start+count)
				}
			}
		}
	}
	start := (end + subIDBlockSize - 1) / subIDBlockSize * subIDBlockSize
	if start > 1<<31-subIDBlockSize {
		return 0, errors.New("no free subordinate ID range")
	}
	return start, nil
}

// RestrictLogins keeps the manager's group equal to the restricted runner
// users and tells sshd to refuse that group, which also blocks SFTP.
func (linuxHost) RestrictLogins(ctx context.Context, users []string) error {
	_, groupErr := user.LookupGroup(loginGroup)
	if len(users) == 0 {
		var errs []error
		if managedFile(sshDropIn) {
			errs = append(errs, os.Remove(sshDropIn))
			errs = append(errs, reloadSSH(ctx))
		}
		if groupErr == nil {
			_, err := command(ctx, "/usr/sbin/groupdel", loginGroup)
			errs = append(errs, err)
		}
		return errors.Join(errs...)
	}
	if groupErr != nil {
		if _, err := command(ctx, "/usr/sbin/groupadd", "--system", loginGroup); err != nil {
			return err
		}
	}
	if _, err := command(ctx, "/usr/bin/gpasswd", "-M", strings.Join(users, ","), loginGroup); err != nil {
		return err
	}
	if !exists("/usr/sbin/sshd") {
		return nil // no SSH server: nothing accepts SSH or SFTP logins
	}
	if !exists(filepath.Dir(sshDropIn)) {
		return errors.New("this SSH server has no sshd_config.d folder, so the manager cannot add its policy; deny the runner users in sshd_config yourself or choose the standard profile")
	}
	want := managedMarker + "DenyGroups " + loginGroup + "\n"
	if data, err := os.ReadFile(sshDropIn); err == nil && string(data) == want {
		return nil
	} else if err == nil && !managedFile(sshDropIn) {
		return fmt.Errorf("%s exists and was not written by this app; nothing was changed", sshDropIn)
	}
	if err := os.WriteFile(sshDropIn, []byte(want), 0o644); err != nil {
		return err
	}
	if out, err := command(ctx, "/usr/sbin/sshd", "-t"); err != nil {
		_ = os.Remove(sshDropIn)
		return fmt.Errorf("the SSH server rejected the login policy, so it was removed again: %s", tail(out, 3))
	}
	return reloadSSH(ctx)
}

// reloadSSH reloads the SSH server: ssh.service on Debian and Ubuntu,
// sshd.service on Fedora. systemctl fails outright when one named unit is
// missing, so each is tried alone.
func reloadSSH(ctx context.Context) error {
	var errs []error
	for _, unit := range []string{"ssh.service", "sshd.service"} {
		out, err := command(ctx, "/usr/bin/systemctl", "try-reload-or-restart", unit)
		if err == nil {
			return nil
		}
		if !strings.Contains(out, "not found") {
			errs = append(errs, err)
		}
	}
	return errors.Join(errs...)
}

// RestrictOutbound loads an nftables table that lets these users reach only
// DNS, HTTP and HTTPS, and a boot service that loads it again before runners start.
func (linuxHost) RestrictOutbound(ctx context.Context, uids []int) error {
	unit := "/etc/systemd/system/" + outboundUnit + ".service"
	if len(uids) == 0 {
		if !exists(unit) {
			return nil
		}
		_, _ = command(ctx, "/usr/bin/systemctl", "disable", "--now", outboundUnit)
		_, _ = command(ctx, "/usr/sbin/nft", "delete", "table", "inet", nftTable)
		err := errors.Join(os.Remove(unit), os.Remove(outboundRules))
		_ = os.Remove(filepath.Dir(outboundRules))
		_, reloadErr := command(ctx, "/usr/bin/systemctl", "daemon-reload")
		return errors.Join(err, reloadErr)
	}
	if !exists("/usr/sbin/nft") {
		return errors.New("limiting outbound traffic needs nftables; install the nftables package")
	}
	ids := make([]string, len(uids))
	for i, id := range uids {
		ids[i] = strconv.Itoa(id)
	}
	sort.Strings(ids)
	// The first two lines replace the table atomically when the file is loaded.
	rules := managedMarker + "table inet " + nftTable + "\ndelete table inet " + nftTable + "\n" +
		"table inet " + nftTable + " {\n\tchain output {\n\t\ttype filter hook output priority filter; policy accept;\n" +
		"\t\tmeta skuid != { " + strings.Join(ids, ", ") + " } accept\n" +
		"\t\toifname \"lo\" accept\n\t\tudp dport 53 accept\n\t\ttcp dport { 53, 80, 443 } accept\n" +
		"\t\treject with icmpx admin-prohibited\n\t}\n}\n"
	if err := os.MkdirAll(filepath.Dir(outboundRules), 0o755); err != nil {
		return err
	}
	if err := os.WriteFile(outboundRules, []byte(rules), 0o644); err != nil {
		return err
	}
	service := managedMarker + "[Unit]\nDescription=Outbound limits for GitHub runner users\nBefore=network-pre.target\nWants=network-pre.target\n\n" +
		"[Service]\nType=oneshot\nRemainAfterExit=yes\nExecStart=/usr/sbin/nft -f " + outboundRules + "\nExecStop=/usr/sbin/nft delete table inet " + nftTable + "\n\n" +
		"[Install]\nWantedBy=multi-user.target\n"
	if err := os.WriteFile(unit, []byte(service), 0o644); err != nil {
		return err
	}
	// Runner units require this one, so restarting it would restart every
	// runner and cancel their jobs: start it if needed, then swap the table.
	for _, args := range [][]string{{"daemon-reload"}, {"enable", outboundUnit}, {"start", outboundUnit}} {
		if _, err := command(ctx, "/usr/bin/systemctl", args...); err != nil {
			return err
		}
	}
	_, err := command(ctx, "/usr/sbin/nft", "-f", outboundRules)
	return err
}

// Controls checks each isolation control against the live system, as the
// service would see it.
func (linuxHost) Controls(ctx context.Context, r *Record, a Account) []Isolation {
	var cs []Isolation
	login := Isolation{Name: "Interactive login", Available: true, Enforced: true, Detail: "No login shell and no usable password"}
	if p := (linuxHost{}).UserProblems(ctx, a); len(p) > 0 {
		login.Enforced, login.Detail = false, strings.Join(p, "; ")
	}
	cs = append(cs, login)
	if !r.Request.IsRestricted() {
		return cs
	}
	ssh := Isolation{Name: "SSH and SFTP login", Available: true, Enforced: true, Detail: "No SSH server is installed"}
	if exists("/usr/sbin/sshd") {
		out, err := command(ctx, "/usr/sbin/sshd", "-T", "-C", "user="+a.Name+",host=localhost,addr=127.0.0.1")
		member := false
		if g, gerr := user.LookupGroup(loginGroup); gerr == nil {
			gid, _ := strconv.Atoi(g.Gid)
			fresh, _, _ := lookupAccount(a.Name)
			member = contains(intsToStrings(fresh.Groups), strconv.Itoa(gid))
		}
		denied := err == nil && regexp.MustCompile(`(?mi)^denygroups .*\b`+loginGroup+`\b`).MatchString(out)
		ssh.Enforced = denied && member
		ssh.Detail = "sshd refuses members of " + loginGroup + ", checked with sshd -T"
		if !ssh.Enforced {
			ssh.Detail = "sshd does not refuse " + a.Name + " (sshd -T shows no matching DenyGroups)"
		}
	}
	cs = append(cs, ssh)
	unit := ServiceName(r.Request.Name)
	show, _ := command(ctx, "/usr/bin/systemctl", "show", unit, "-p", "NoNewPrivileges,ProtectSystem,ProtectHome,PrivateTmp")
	sandboxed := strings.Contains(show, "NoNewPrivileges=yes") && strings.Contains(show, "ProtectSystem=strict") && strings.Contains(show, "ProtectHome=tmpfs")
	sandbox := Isolation{Name: "Service sandbox", Available: true, Enforced: sandboxed, Detail: "Read-only system, private /tmp, other homes hidden, no privilege gain"}
	if !sandboxed {
		sandbox.Detail = "the service unit is missing its sandbox settings; repair the runner"
	}
	cs = append(cs, sandbox)
	access := Isolation{Name: "Effective access as the service", Available: true, Enforced: true, Detail: "Checked inside the service sandbox: workspace and granted folders work, your home and the manager's state are hidden, sudo is refused"}
	if problems := sandboxProblems(ctx, r, a); problems != "" {
		access.Enforced, access.Detail = false, problems
	}
	cs = append(cs, access)
	if r.Request.Outbound == OutboundWeb {
		out, err := command(ctx, "/usr/sbin/nft", "-n", "list", "table", "inet", nftTable)
		ok := err == nil && outboundCovers(out, a.UID)
		c := Isolation{Name: "Outbound network", Available: true, Enforced: ok, Detail: "Only DNS, HTTP and HTTPS leave this computer as " + a.Name}
		if !ok {
			c.Detail = "the nftables rule for " + a.Name + " is not loaded"
		}
		cs = append(cs, c)
	}
	return cs
}

// outboundCovers reports whether the listed table filters uid; nft prints a
// one-element set as a bare value.
func outboundCovers(table string, uid int) bool {
	id := strconv.Itoa(uid)
	return regexp.MustCompile(`skuid != (\{[^}]*\b` + id + `\b[^}]*\}|` + id + `\b)`).MatchString(table)
}

func intsToStrings(ns []int) []string {
	out := make([]string, len(ns))
	for i, n := range ns {
		out[i] = strconv.Itoa(n)
	}
	return out
}

// sandboxProblems runs fixed checks with the service's own user and sandbox,
// passing paths as arguments, never inside the script text.
func sandboxProblems(ctx context.Context, r *Record, a Account) string {
	const script = `fail=""; while [ $# -gt 1 ]; do m=$1; p=$2; shift 2; case $m in ` +
		`w) test -w "$p" || fail="$fail cannot write $p;";; r) test -r "$p" || fail="$fail cannot read $p;";; ` +
		`n) test -r "$p" && fail="$fail can read $p;";; esac; done; ` +
		`/usr/bin/sudo -n true 2>/dev/null && fail="$fail sudo works;"; printf %s "$fail"`
	args := []string{"--quiet", "--wait", "--pipe", "--collect", "--uid=" + a.Name, "--gid=" + strconv.Itoa(a.GID)}
	props, err := sandbox(r, a)
	if err != nil {
		return err.Error()
	}
	for _, p := range props {
		args = append(args, "-p", p)
	}
	args = append(args, "/bin/sh", "-c", script, "sh", "w", firstSet(r.Workspace, r.Request.WorkspaceFor()), "n", filepath.Join(Base, "state", "journal"))
	if owner, err := user.LookupId(strconv.Itoa(r.Owner)); err == nil && r.Owner != 0 && owner.HomeDir != "" {
		args = append(args, "n", owner.HomeDir)
	}
	for _, g := range r.Grants {
		switch g.Access {
		case ReadWrite:
			args = append(args, "w", g.Path)
		case ReadOnly:
			args = append(args, "r", g.Path)
		}
	}
	out, err := command(ctx, "/usr/bin/systemd-run", args...)
	if err != nil {
		return "could not run the check inside the sandbox: " + tail(out, 2)
	}
	return strings.TrimSpace(out)
}

// sandbox is the systemd hardening for a restricted runner. Writable: its own
// files, workspace, home and read-and-write folders. A path systemd would read
// differently (quotes, backslashes, % specifiers, control characters) is
// refused: the home folder comes from the user database, not from checked input.
func sandbox(r *Record, a Account) ([]string, error) {
	if !r.Request.IsRestricted() {
		return nil, nil
	}
	var rw, bind, bindRO, bad []string
	place := func(p string, write bool) {
		if strings.ContainsAny(p, forbiddenPathChars) {
			bad = append(bad, fmt.Sprintf("%q", p))
			return
		}
		hidden := p == "/home" || strings.HasPrefix(p, "/home/") || p == "/root" || strings.HasPrefix(p, "/root/")
		switch {
		case hidden && write:
			bind = append(bind, p)
		case hidden:
			bindRO = append(bindRO, p)
		case write:
			rw = append(rw, p)
		}
	}
	place(InstallDir(r.Request.Name), true)
	place(firstSet(r.Workspace, r.Request.WorkspaceFor()), true)
	place(a.Home, true)
	for _, g := range r.Grants {
		if g.Access == ReadWrite || g.Access == ReadOnly {
			place(g.Path, g.Access == ReadWrite)
		}
	}
	// No RestrictSUIDSGID: it answers openat2 with ENOSYS, and GNU tar on Ubuntu 26.04
	// then cannot unpack actions. NoNewPrivileges still keeps setuid files from gaining anything here.
	props := []string{"NoNewPrivileges=yes", "ProtectSystem=strict", "ProtectHome=tmpfs", "PrivateTmp=yes",
		"ProtectKernelTunables=yes", "ProtectKernelModules=yes", "ProtectKernelLogs=yes", "ProtectControlGroups=yes",
		"LockPersonality=yes", "InaccessiblePaths=-" + quote(filepath.Join(Base, "state"))}
	if r.Request.Docker && !r.Request.DockerRootful {
		bind = append(bind, fmt.Sprintf("-/run/user/%d", a.UID))
	}
	for _, kv := range []struct {
		key   string
		paths []string
	}{{"ReadWritePaths", rw}, {"BindPaths", bind}, {"BindReadOnlyPaths", bindRO}} {
		if len(kv.paths) > 0 {
			quoted := make([]string, len(kv.paths))
			for i, p := range kv.paths {
				quoted[i] = quote(p)
			}
			props = append(props, kv.key+"="+strings.Join(quoted, " "))
		}
	}
	if len(bad) > 0 {
		return nil, fmt.Errorf("the runner sandbox cannot name %s: rename it without quotes, backslashes, %% or control characters", strings.Join(bad, ", "))
	}
	return props, nil
}

// quote wraps a path for a systemd list. A leading "-" stays outside. sandbox
// already refused quotes and backslashes; escaping them is a second guard.
func quote(p string) string {
	if strings.HasPrefix(p, "-") {
		return "-" + quote(p[1:])
	}
	return `"` + systemdEscaper.Replace(p) + `"`
}

var systemdEscaper = strings.NewReplacer(`\`, `\\`, `"`, `\"`)

// Runtime libraries the .NET-based runner needs, by shared object, with the
// Debian/Ubuntu package that provides each. setfacl comes from acl.
var linuxLibraries = map[string][]string{
	"libicuuc.so":         {"libicu"},
	"libgssapi_krb5.so.2": {"libkrb5-3"},
	"libz.so.1":           {"zlib1g"},
	"libssl.so.3":         {"libssl3t64", "libssl3"},
}

// fedoraPackages names the Fedora package for each library in linuxLibraries and
// each Debian tool package that is named differently there. Fedora 45 moved to
// OpenSSL 4 while the runner's .NET loads libssl.so.3.
var fedoraPackages = map[string]string{
	"libicuuc.so": "libicu", "libgssapi_krb5.so.2": "krb5-libs", "libz.so.1": "zlib-ng-compat", "libssl.so.3": "openssl3-libs",
	"uidmap": "shadow-utils", "dbus-user-session": "dbus-daemon",
}

// dependencyAdvice tells a non-apt system what to install: shared libraries by
// file name (package names differ between distributions), tools by package,
// and on Fedora the exact dnf command.
func dependencyAdvice(missing, libraries []string, fedora bool) string {
	var needs, dnf []string
	sort.Strings(libraries)
	for _, so := range libraries {
		needs = append(needs, so)
		dnf = append(dnf, fedoraPackages[so])
	}
	for _, pkg := range missing {
		if !slices.ContainsFunc(libraries, func(so string) bool { return linuxLibraries[so][0] == pkg }) {
			needs = append(needs, pkg)
			dnf = append(dnf, cmp.Or(fedoraPackages[pkg], pkg))
		}
	}
	if fedora {
		return "the runner needs " + strings.Join(needs, ", ") + "; install them with: sudo dnf install " + strings.Join(dnf, " ")
	}
	return "the runner needs " + strings.Join(needs, ", ") + "; install the packages that provide them with your package manager (automatic installation supports apt-based systems)"
}

// MissingDependencies names the missing runtime libraries by their package
// family; InstallDependencies resolves them to this release's apt packages.
func (linuxHost) MissingDependencies(req *Request) ([]string, error) {
	cache, err := exec.Command("/sbin/ldconfig", "-p").Output()
	if err != nil {
		return nil, errors.New("could not read the shared library cache")
	}
	var missing, libraries []string
	for so, pkgs := range linuxLibraries {
		if !strings.Contains(string(cache), so) {
			missing = append(missing, pkgs[0])
			libraries = append(libraries, so)
		}
	}
	if _, err := os.Stat("/usr/bin/setfacl"); err != nil {
		missing = append(missing, "acl")
	}
	if req != nil && req.Outbound == OutboundWeb && !exists("/usr/sbin/nft") {
		missing = append(missing, "nftables")
	}
	if req != nil && req.Docker && !req.DockerRootful {
		if !exists("/usr/bin/newuidmap") {
			missing = append(missing, "uidmap")
		}
		if !exists("/usr/bin/slirp4netns") && !exists("/usr/bin/pasta") {
			missing = append(missing, "slirp4netns")
		}
		if !exists("/usr/lib/systemd/user/dbus.socket") {
			missing = append(missing, "dbus-user-session")
		}
		if exists("/usr/bin/dockerd") && !exists(rootlessTool) {
			missing = append(missing, "docker-ce-rootless-extras")
		}
	}
	sort.Strings(missing)
	if len(missing) > 0 {
		if _, err := os.Stat("/usr/bin/apt-get"); err != nil {
			return missing, errors.New(dependencyAdvice(missing, libraries, exists("/etc/fedora-release")))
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

func (linuxHost) Stage(ctx context.Context, dir string, asset runnerpkg.Asset) error {
	return stage(ctx, dir, asset)
}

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
	props, err := sandbox(r, a)
	if err != nil {
		return err
	}
	dir := InstallDir(r.Request.Name)
	deps, env := "", ""
	if r.Request.Outbound == OutboundWeb {
		deps += "Requires=" + outboundUnit + ".service\nAfter=" + outboundUnit + ".service\n" // never run unfiltered
	}
	if r.Request.Docker && !r.Request.DockerRootful {
		deps += fmt.Sprintf("Wants=user@%d.service\nAfter=user@%d.service\n", a.UID, a.UID)
		env = fmt.Sprintf("Environment=%s XDG_RUNTIME_DIR=/run/user/%d\n", rootlessHost(a), a.UID)
	}
	unit := fmt.Sprintf(`[Unit]
Description=GitHub Actions Runner (%s) managed by GitHub Runner Manager
After=network-online.target
Wants=network-online.target
%s
[Service]
ExecStart=%s
User=%s
WorkingDirectory=%s
KillMode=process
KillSignal=SIGTERM
TimeoutStopSec=5min
%s%s%s
[Install]
WantedBy=multi-user.target
`, r.Request.Name, deps, script, a.Name, dir, env, limitLines(&r.Request), strings.Join(append(props, ""), "\n"))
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

// limitLines are the unit's processor and memory limits. A job over the memory
// limit is ended without taking the runner down with it.
func limitLines(r *Request) string {
	lines := ""
	if r.CPUPercent != 0 {
		lines += fmt.Sprintf("CPUQuota=%d%%\n", r.CPUPercent)
	}
	if r.MemoryMB != 0 {
		lines += fmt.Sprintf("MemoryMax=%dM\nOOMPolicy=continue\n", r.MemoryMB)
	}
	return lines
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

func (linuxHost) Busy(r *Record, a Account) (bool, error) { return busy(r, a) }

func (linuxHost) Logs(r *Record, lines int) (string, error) {
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	out, err := command(ctx, "/usr/bin/journalctl", "--no-pager", "-o", "short-iso", "-n", fmt.Sprint(lines), "-u", ServiceName(r.Request.Name))
	return out + diagTail(r, lines), err
}

// ReleaseRights: the manager adds no OS rights here; group membership, ACLs,
// rootless Docker and login and outbound policies are released per peer.
func (linuxHost) ReleaseRights(Account) error { return nil }
