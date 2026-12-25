package runners

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"slices"
	"strings"
	"time"
)

// Everyday care of a runner that is already set up: waiting for its job,
// registering it again, cleaning its work folder, and the variables and
// limits its jobs get.

type waitKey struct{}

// WhenIdle makes the operation called with ctx wait until the runner's job has
// finished instead of being refused. The helper waits, so the authorization is
// asked for at once and not when the job ends.
func WhenIdle(ctx context.Context) context.Context { return context.WithValue(ctx, waitKey{}, true) }

// Waits reports whether ctx came from WhenIdle.
func Waits(ctx context.Context) bool { w, _ := ctx.Value(waitKey{}).(bool); return w }

// waitable operations can wait for a job. The others carry tokens that expire
// after an hour, or never disturb a job.
var waitable = map[string]bool{"control": true, "repair": true, "update": true, "rollback": true, "reconfigure": true, "clean": true}

var errJobRunning = errors.New("a job is running")

var idlePoll = 2 * time.Second

// waitIdle returns once the runner runs no job.
func waitIdle(ctx context.Context, h Host, name string, owner int, progress Progress) error {
	said := false
	for {
		rec, err := LoadRecord(name) // read again: it may be changed or removed meanwhile
		if err != nil {
			return err
		}
		if owner != 0 && rec.Owner != owner {
			return fmt.Errorf("runner %s belongs to another user of this computer", name)
		}
		if err := guardJob(h, rec, false, "this has to wait"); !errors.Is(err, errJobRunning) {
			return err
		}
		if !said {
			note(progress, "wait", "Waiting for the running job to finish")
			said = true
		}
		select {
		case <-ctx.Done():
			return errors.New("stopped waiting for the job; nothing was changed")
		case <-time.After(idlePoll):
		}
	}
}

// Reregister registers a runner again after GitHub dropped it: it deletes a
// runner that stayed offline for long, an ephemeral one after its job, or one
// somebody removed there. Files, user, access and settings stay.
func Reregister(ctx context.Context, h Host, name, token string, owner int, force bool, progress Progress) (*Record, error) {
	if token == "" {
		return nil, errors.New("registering again needs a registration token or a connected account")
	}
	rec, _, unlock, err := lifecycleStart(ctx, h, name, owner, force, "registering again restarts its service")
	if err != nil {
		return nil, err
	}
	defer unlock()
	unlockHost, err := lockHost(ctx)
	if err != nil {
		return nil, err
	}
	defer unlockHost()
	if rec.Request.JIT {
		return nil, errors.New("a just-in-time runner registers for each job by itself")
	}
	if err := rec.Request.Target.Supported(); err != nil {
		return nil, err
	}
	if err := h.RemoveService(ServiceName(name)); err != nil {
		return nil, err
	}
	removeRegistration(name)
	rec.Request.Adopt = "" // its own registration from now on
	rec.Registered, rec.Installed, rec.Replace = false, false, true
	for _, s := range []string{StepRegister, StepService, StepVerify} {
		rec.step(s).Status = Pending
	}
	if err := rec.save(); err != nil {
		return rec, err
	}
	return rec, finish(rec, run(ctx, rec, installSteps, progress, func(step string) (string, error) {
		return installStep(ctx, h, rec, step, token)
	}))
}

// PlanRegister lists what Reregister changes, without changing anything.
func PlanRegister(name string) ([]ReviewItem, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	if rec.Request.JIT {
		return nil, errors.New("a just-in-time runner registers for each job by itself")
	}
	if err := rec.Request.Target.Supported(); err != nil {
		return nil, err
	}
	return []ReviewItem{
		jobState(NativeHost(), rec),
		{Title: "Register", Detail: name + " registers again with " + rec.Request.Target.URL() + "; a runner GitHub still has under this name is replaced"},
		{Title: "Service", Detail: "Installed again and started"},
		{Title: "Kept", Detail: "Files, work folder, user, access and settings"},
	}, nil
}

// RegisterHost registers a runner of this computer again through the helper.
func RegisterHost(ctx context.Context, name, token string, force bool, progress Progress) (*Record, error) {
	return result(Call(ctx, HelperRequest{Op: "register", Name: name, Token: token, Force: force}, progress))
}

// Clean deletes what jobs left in a runner's work folder: checkouts,
// downloaded actions and temporary files. The tool cache stays, because the
// manager's toolchains and setup-* actions use it. The next job starts fresh.
func Clean(ctx context.Context, h Host, name string, owner int, force bool, progress Progress) (freed int64, err error) {
	rec, _, unlock, err := lifecycleStart(ctx, h, name, owner, force, "cleaning stops its service")
	if err != nil {
		return 0, err
	}
	defer unlock()
	ws := firstSet(rec.Workspace, rec.Request.WorkspaceFor())
	if !rec.WorkspaceCreated {
		return 0, fmt.Errorf("%s existed before setup and may hold files that no job made; clean it by hand", ws)
	}
	entries, err := os.ReadDir(ws)
	if err != nil {
		return 0, err
	}
	service := ServiceName(name)
	before, err := h.ServiceState(service)
	if err != nil {
		return 0, err
	}
	if before.Running {
		note(progress, "clean", "Stopping the runner service")
		if err := h.ControlService(service, "stop"); err != nil {
			return 0, err
		}
		defer func() { err = errors.Join(err, h.ControlService(service, "start")) }()
	}
	note(progress, "clean", "Deleting job files in "+ws)
	for _, e := range entries {
		if ctx.Err() != nil {
			return freed, errors.New("stopped; the files deleted so far are gone")
		}
		if e.Name() == filepath.Base(toolCache(rec)) {
			continue
		}
		p := filepath.Join(ws, e.Name())
		size := folderSize(p)
		if rerr := os.RemoveAll(p); rerr != nil {
			err = errors.Join(err, rerr)
			continue
		}
		freed += size
	}
	return freed, err
}

func folderSize(root string) (size int64) {
	_ = filepath.WalkDir(root, func(_ string, d fs.DirEntry, err error) error {
		if err != nil {
			return nil // only a report: count what can be read
		}
		if info, err := d.Info(); err == nil && info.Mode().IsRegular() {
			size += info.Size()
		}
		return nil
	})
	return size
}

// PlanClean lists what Clean changes, without changing anything.
func PlanClean(name string) ([]ReviewItem, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	ws := firstSet(rec.Workspace, rec.Request.WorkspaceFor())
	if !rec.WorkspaceCreated {
		return nil, fmt.Errorf("%s existed before setup and may hold files that no job made; clean it by hand", ws)
	}
	return []ReviewItem{
		jobState(NativeHost(), rec),
		{Title: "Deleted", Detail: "Checkouts, downloaded actions and temporary files in " + ws, Risk: "Files a job left there on purpose are deleted too"},
		{Title: "Kept", Detail: "The tool cache in " + toolCache(rec) + ", the registration and all settings"},
		{Title: "Service", Detail: "Stopped while the files are deleted, then started again"},
	}, nil
}

// CleanHost cleans a runner's work folder through the helper and says what it freed.
func CleanHost(ctx context.Context, name string, force bool, progress Progress) (string, error) {
	r, err := Call(ctx, HelperRequest{Op: "clean", Name: name, Force: force}, progress)
	if err == nil && r.Error != "" {
		err = errors.New(r.Error)
	}
	return r.Text, err
}

func bytesText(n int64) string {
	if n >= 1<<30 {
		return fmt.Sprintf("%.1f GiB", float64(n)/(1<<30))
	}
	return fmt.Sprintf("%.1f MiB", float64(n)/(1<<20))
}

// Limits of the settings a runner's jobs get.
const (
	maxEnv       = 50
	maxEnvValue  = 4096
	minMemoryMB  = 512 // the runner itself needs about 200 MB
	minCPU       = 10
	maxCPU       = 100 * 1024
	maxMemoryMB  = 64 << 20
	envFile      = ".env"
	envFileLimit = 1 << 20
)

var envName = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]{0,99}$`)

// checkEnv validates variables for jobs. The runner sets some names itself.
func checkEnv(env map[string]string) error {
	var problems []error
	if len(env) > maxEnv {
		problems = append(problems, fmt.Errorf("set at most %d variables", maxEnv))
	}
	for _, k := range slices.Sorted(maps.Keys(env)) {
		upper := strings.ToUpper(k)
		switch {
		case !envName.MatchString(k):
			problems = append(problems, fmt.Errorf("variable %q: use letters, digits and '_', not starting with a digit", k))
		case upper == "PATH" || strings.HasPrefix(upper, "GITHUB_") || strings.HasPrefix(upper, "RUNNER_") || strings.HasPrefix(upper, "ACTIONS_RUNNER_INPUT_"):
			problems = append(problems, fmt.Errorf("variable %s is set by the runner itself", k))
		case len(env[k]) > maxEnvValue || strings.ContainsFunc(env[k], func(r rune) bool { return r < ' ' || r == 0x7f }):
			problems = append(problems, fmt.Errorf("variable %s: use at most %d characters on one line", k, maxEnvValue))
		}
	}
	return errors.Join(problems...)
}

func checkLimits(cpu, memory int) error {
	var problems []error
	if cpu != 0 && (cpu < minCPU || cpu > maxCPU) {
		problems = append(problems, errors.New("processor limit: use 0.1 or more processors"))
	}
	if memory != 0 && (memory < minMemoryMB || memory > maxMemoryMB) {
		problems = append(problems, fmt.Errorf("memory limit: use %d MB or more", minMemoryMB))
	}
	return errors.Join(problems...)
}

// limitsSupported refuses limits the operating system has no service setting for.
func limitsSupported(goos string, r *Request) error {
	if goos != "linux" && (r.CPUPercent != 0 || r.MemoryMB != 0) {
		return errors.New("processor and memory limits need Linux")
	}
	return nil
}

func limitsText(r *Request) string {
	var parts []string
	if r.CPUPercent != 0 {
		parts = append(parts, fmt.Sprintf("%g processors", float64(r.CPUPercent)/100))
	}
	if r.MemoryMB != 0 {
		parts = append(parts, fmt.Sprintf("%g GiB of memory", float64(r.MemoryMB)/1024))
	}
	text := "At most " + strings.Join(parts, " and ") + " for the runner and its jobs. A job that needs more memory is ended"
	if r.Docker {
		text += ". Docker containers run outside the service and are not limited"
	}
	return text
}

// writeEnv puts the runner's variables into its .env file, which the runner
// reads when it starts and passes on to jobs. Lines it did not write stay.
func writeEnv(rec *Record, acct Account) error {
	if len(rec.Request.Env) == 0 && len(rec.EnvSet) == 0 {
		return nil
	}
	path := filepath.Join(InstallDir(rec.Request.Name), envFile)
	data, err := readPlain(path, envFileLimit)
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	var lines []string
	for l := range strings.SplitSeq(string(data), "\n") {
		l = strings.TrimRight(l, "\r")
		key, _, _ := strings.Cut(l, "=")
		if _, set := rec.Request.Env[key]; l != "" && !set && !slices.Contains(rec.EnvSet, key) {
			lines = append(lines, l)
		}
	}
	keys := slices.Sorted(maps.Keys(rec.Request.Env))
	for _, k := range keys {
		lines = append(lines, k+"="+rec.Request.Env[k])
	}
	// Written beside it and moved: never through a link the runner user left.
	tmp := path + ".new"
	_ = os.Remove(tmp)
	f, err := os.OpenFile(tmp, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return err
	}
	eol := "\n"
	if runtime.GOOS == "windows" {
		eol = "\r\n"
	}
	_, werr := f.WriteString(strings.Join(append(lines, ""), eol))
	if err := errors.Join(werr, giveFile(f, acct), f.Close()); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	if err := os.Rename(tmp, path); err != nil {
		return err
	}
	rec.EnvSet = keys
	return nil
}

// useProxy lets this process download through the proxy the runner was given.
func useProxy(r *Request) {
	for k, v := range r.Env {
		switch k := strings.ToUpper(k); k {
		case "HTTP_PROXY", "HTTPS_PROXY", "NO_PROXY":
			_ = os.Setenv(k, v)
		}
	}
}
