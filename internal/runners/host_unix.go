//go:build linux || darwin

package runners

import (
	"bytes"
	"context"
	"errors"
	"io/fs"
	"os"
	"os/exec"
	"os/user"
	"path/filepath"
	"runtime"
	"strconv"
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
	uid, _ := strconv.Atoi(u.Uid)
	gid, _ := strconv.Atoi(u.Gid)
	a := Account{Name: name, UID: uid, GID: gid, Home: u.HomeDir}
	ids, _ := u.GroupIds()
	for _, id := range ids {
		n, err := strconv.Atoi(id)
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

func busy(a Account) bool {
	return exec.Command("/usr/bin/pgrep", "-u", strconv.Itoa(a.UID), "-f", "Runner.Worker").Run() == nil
}

// copyRunsvc places the upstream service wrapper where svc.sh would put it.
func copyRunsvc(r *Record, a Account) (string, error) {
	dir := InstallDir(r.Request.Name)
	data, err := os.ReadFile(filepath.Join(dir, "bin", "runsvc.sh"))
	if err != nil {
		return "", errors.New("the runner package has no bin/runsvc.sh; repair the runner files")
	}
	dst := filepath.Join(dir, "runsvc.sh")
	if err := os.WriteFile(dst, data, 0o755); err != nil {
		return "", err
	}
	return dst, os.Chown(dst, a.UID, a.GID)
}

// diagTail returns the end of the newest runner diagnostic log.
func diagTail(r *Record, lines int) string {
	matches, _ := filepath.Glob(filepath.Join(InstallDir(r.Request.Name), "_diag", "Runner_*.log"))
	if len(matches) == 0 {
		return ""
	}
	newest := matches[len(matches)-1]
	data, err := os.ReadFile(newest)
	if err != nil {
		return ""
	}
	return "\n--- " + filepath.Base(newest) + " ---\n" + lastLines(string(data), lines)
}

func lastLines(text string, n int) string {
	lines := bytes.Split([]byte(text), []byte("\n"))
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	return string(bytes.Join(lines, []byte("\n")))
}
