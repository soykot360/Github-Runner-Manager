//go:build linux || darwin

package runners

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"syscall"

	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

const safePath = "PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"

func ownerOf(info fs.FileInfo) int {
	if st, ok := info.Sys().(*syscall.Stat_t); ok {
		return int(st.Uid)
	}
	return -1
}

// command runs a fixed system tool and returns its combined output.
func command(ctx context.Context, name string, args ...string) (string, error) {
	cmd := exec.CommandContext(ctx, name, args...)
	cmd.Env = []string{safePath, "LANG=C"}
	var out bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &out
	err := cmd.Run()
	if err != nil {
		return out.String(), errors.Join(err, errors.New(tail(out.String(), 4)))
	}
	return out.String(), nil
}

func lookupAccount(name string, adminGroups ...string) (Account, bool, error) {
	u, err := user.Lookup(name)
	var unknown user.UnknownUserError
	if errors.As(err, &unknown) {
		return Account{Name: name}, false, nil
	}
	if err != nil {
		return Account{}, false, err
	}
	uid, err := parseID(u.Uid)
	if err != nil {
		return Account{}, false, fmt.Errorf("user %s: %w", name, err) // never fall back to 0, which is root
	}
	gid, err := parseID(u.Gid)
	if err != nil {
		return Account{}, false, fmt.Errorf("user %s: %w", name, err)
	}
	a := Account{Name: name, UID: uid, GID: gid, Home: u.HomeDir}
	ids, _ := u.GroupIds()
	for _, id := range ids {
		n, err := parseID(id)
		if err != nil {
			continue
		}
		a.Groups = append(a.Groups, n)
		if g, err := user.LookupGroupId(id); err == nil {
			for _, admin := range adminGroups {
				a.Admin = a.Admin || g.Name == admin
			}
		}
	}
	return a, true, nil
}

// parseID reads a user or group ID.
// shortcut: IDs above 2^31-1 are refused; no runner account uses one.
func parseID(s string) (int, error) {
	n, err := strconv.ParseInt(s, 10, 32)
	if err != nil || n < 0 {
		return 0, fmt.Errorf("unusable user or group ID %q", s)
	}
	return int(n), nil
}

func runAs(ctx context.Context, a Account, dir string, env []string, name string, args ...string) (string, error) {
	cmd := exec.CommandContext(ctx, name, args...)
	cmd.Dir = dir
	cmd.Env = append([]string{safePath, "HOME=" + a.Home, "USER=" + a.Name, "LOGNAME=" + a.Name, "LANG=C.UTF-8"}, env...)
	groups := make([]uint32, len(a.Groups))
	for i, g := range a.Groups {
		groups[i] = uint32(g)
	}
	cmd.SysProcAttr = &syscall.SysProcAttr{Credential: &syscall.Credential{Uid: uint32(a.UID), Gid: uint32(a.GID), Groups: groups}}
	var out bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &out
	err := cmd.Run()
	return out.String(), err
}

func canAccess(ctx context.Context, a Account, path, mode string) bool {
	flag := map[string]string{"read": "-r", "write": "-w", "traverse": "-x"}[mode]
	if flag == "" {
		return false
	}
	_, err := runAs(ctx, a, "/", nil, "/bin/test", flag, path)
	return err == nil
}

// stage downloads and verifies the pinned runner and moves it into dir.
func stage(ctx context.Context, dir string) error {
	bundle, err := runnerpkg.Stage(ctx, filepath.Dir(dir), runtime.GOOS, runtime.GOARCH)
	if err != nil {
		return err
	}
	defer os.RemoveAll(filepath.Dir(bundle))
	if err := os.Remove(dir); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	if err := os.Rename(bundle, dir); err != nil {
		return err
	}
	return os.Chmod(dir, 0o700)
}

// busy looks for this runner's job worker. The worker's command line starts
// with the runner's own install folder, so runners sharing a user are told apart.
func busy(r *Record, a Account) (bool, error) {
	pattern := "^" + regexp.QuoteMeta(filepath.Join(InstallDir(r.Request.Name), "bin", "Runner.Worker"))
	err := exec.Command("/usr/bin/pgrep", "-u", strconv.Itoa(a.UID), "-f", pattern).Run()
	var exit *exec.ExitError
	switch {
	case err == nil:
		return true, nil
	case errors.As(err, &exit) && exit.ExitCode() == 1:
		return false, nil
	}
	return false, fmt.Errorf("pgrep: %w", err)
}

// sudoProblem reports sudo rules that let the account act as someone else.
func sudoProblem(ctx context.Context, name string) string {
	if _, err := os.Stat("/usr/bin/sudo"); err != nil {
		return ""
	}
	out, err := command(ctx, "/usr/bin/sudo", "-n", "-l", "-U", name)
	switch {
	case err != nil:
		return "its sudo rules could not be read"
	case strings.Contains(out, "is not allowed to run sudo"):
		return ""
	}
	return "sudo rules let it run commands as another user"
}

// unionPerm combines ACL permissions such as "rX" and "rw-" into "rwX".
func unionPerm(a, b string) string {
	has := map[rune]bool{}
	for _, c := range a + b {
		has[c] = true
	}
	out := ""
	for _, c := range "rw" {
		if has[c] {
			out += string(c)
		}
	}
	switch {
	case has['x']:
		out += "x"
	case has['X']:
		out += "X"
	}
	if out == "" {
		return "---"
	}
	return out
}

// copyRunsvc places the upstream service wrapper where svc.sh would put it.
// The install folder belongs to the runner user, so the copy runs as that
// user: root must never follow links a job could plant there.
func copyRunsvc(r *Record, a Account) (string, error) {
	dir := InstallDir(r.Request.Name)
	dst := filepath.Join(dir, "runsvc.sh")
	if out, err := runAs(context.Background(), a, dir, nil, "/bin/cp", "-f", "--", filepath.Join(dir, "bin", "runsvc.sh"), dst); err != nil {
		return "", fmt.Errorf("the runner package has no usable bin/runsvc.sh; repair the runner files: %s", tail(out, 2))
	}
	if out, err := runAs(context.Background(), a, dir, nil, "/bin/chmod", "755", dst); err != nil {
		return "", errors.New(tail(out, 2))
	}
	return dst, nil
}

// diagTail returns the end of the newest runner diagnostic log, read as the
// runner user because the folder is theirs.
func diagTail(r *Record, lines int) string {
	matches, _ := filepath.Glob(filepath.Join(InstallDir(r.Request.Name), "_diag", "Runner_*.log"))
	if len(matches) == 0 {
		return ""
	}
	a, ok, err := lookupAccount(r.Request.User)
	if err != nil || !ok {
		return ""
	}
	newest := matches[len(matches)-1]
	out, err := runAs(context.Background(), a, "/", nil, "/usr/bin/tail", "-n", strconv.Itoa(lines), "--", newest)
	if err != nil {
		return ""
	}
	return "\n--- " + filepath.Base(newest) + " ---\n" + out
}

// secureDir sets the owner and mode of an existing folder through a handle
// opened without following links, so the path cannot be swapped for a link
// between the check and the change.
func secureDir(path string, a Account, created bool) error {
	f, err := os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_DIRECTORY, 0)
	if err != nil {
		return fmt.Errorf("%s must be a folder, not a link: %w", path, err)
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return err
	}
	if !created && ownerOf(info) != a.UID {
		return fmt.Errorf("workspace %s already exists and belongs to someone else; choose a new folder name", path)
	}
	return errors.Join(f.Chown(a.UID, a.GID), f.Chmod(0o700))
}

func lastLines(text string, n int) string {
	lines := bytes.Split([]byte(text), []byte("\n"))
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	return string(bytes.Join(lines, []byte("\n")))
}
