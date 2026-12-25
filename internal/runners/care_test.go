//go:build linux || darwin

package runners

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

// jobThenIdle reports a job for the first calls of Busy.
type jobThenIdle struct {
	*fakeHost
	left  int
	calls int
}

func (h *jobThenIdle) Busy(*Record, Account) (bool, error) {
	h.calls++
	h.left--
	return h.left >= 0, nil
}

func TestWaitForTheJob(t *testing.T) {
	fake, _ := installed(t, "build")
	defer func(d time.Duration) { idlePoll = d }(idlePoll)
	idlePoll = time.Millisecond
	h := &jobThenIdle{fakeHost: fake, left: 3}
	var said []string
	r := Dispatch(context.Background(), h, HelperRequest{Version: helperProtocol, Op: "control", Name: "build", Action: "stop", Wait: true}, 0, func(s Step) { said = append(said, s.Detail) })
	if r.Error != "" || fake.service.Running || h.calls < 4 || len(said) != 2 {
		t.Fatalf("stop when idle = %+v, running %v, %d checks, said %q", r, fake.service.Running, h.calls, said)
	}
	// Cancelled while it waits: nothing changes.
	fake.service.Running = true
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Millisecond)
	defer cancel()
	h.left = 1 << 30
	if r := Dispatch(ctx, h, HelperRequest{Op: "control", Name: "build", Action: "stop", Wait: true}, 0, nil); !strings.Contains(r.Error, "was not changed") || !fake.service.Running {
		t.Fatalf("cancelled wait = %+v, running %v", r, fake.service.Running)
	}
	// A one-hour token could expire while it waits.
	if r := Dispatch(context.Background(), h, HelperRequest{Op: "remove", Name: "build", Wait: true}, 0, nil); !strings.Contains(r.Error, "cannot wait") {
		t.Fatalf("waiting removal = %+v", r)
	}
	if !Waits(WhenIdle(context.Background(), nil)) || Waits(context.Background()) {
		t.Fatal("the wait is not carried by its context")
	}
	var heard, all []string
	follow := followWait(WhenIdle(context.Background(), func(s Step) { heard = append(heard, s.Status) }), func(s Step) { all = append(all, s.Name) })
	for _, s := range []Step{{Name: stepWait, Status: Running}, {Name: stepWait, Status: Done}, {Name: "clean", Status: Running}} {
		follow(s)
	}
	if len(heard) != 2 || heard[1] != Done || len(all) != 3 {
		t.Fatalf("the follower heard %q of %q", heard, all)
	}
}

func TestReregister(t *testing.T) {
	h, _ := installed(t, "build")
	ctx := context.Background()
	for _, f := range registrationFiles {
		if err := os.WriteFile(filepath.Join(InstallDir("build"), f), []byte("old"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := Reregister(ctx, h, "build", "", 0, false, nil); err == nil || gone(filepath.Join(InstallDir("build"), ".runner")) {
		t.Fatalf("without a token = %v", err)
	}
	if _, err := Reregister(ctx, h, "build", token, 12345, false, nil); err == nil {
		t.Fatal("someone else's runner was registered again")
	}
	h.failToken = true
	_, err := Reregister(ctx, h, "build", token, 0, false, nil)
	rec, _ := LoadRecord("build")
	kept, _ := os.ReadFile(filepath.Join(InstallDir("build"), ".runner"))
	if err == nil || strings.Contains(err.Error(), token) || !rec.Registered || !rec.Installed || !rec.Complete() || string(kept) != "old" || !h.service.Running {
		t.Fatalf("a refused token cost the registration: %v, %+v, %q", err, rec, kept)
	}
	h.failToken = false
	// One cut off partway goes on where it stopped, and still takes over the name.
	rec.Registered, rec.Installed, rec.Replace, rec.step(StepRegister).Status = false, false, true, Pending
	if err := rec.save(); err != nil {
		t.Fatal(err)
	}
	rec, err = Reregister(ctx, h, "build", token, 0, false, nil)
	if last := h.registered[len(h.registered)-1]; err != nil || !rec.Registered || rec.Replace || !strings.HasSuffix(last, "--replace") {
		t.Fatalf("finish = %v, ran %q", err, last)
	}
	if rec, err := Reregister(ctx, h, "build", token, 0, false, nil); err != nil || !rec.Complete() || !h.service.Running || !gone(filepath.Join(InstallDir("build"), ".runner.old")) {
		t.Fatalf("again = %+v, %v", rec, err)
	}
}

func TestClean(t *testing.T) {
	h, req := installed(t, "build")
	h.users[req.User] = Account{Name: req.User, UID: os.Getuid(), GID: os.Getgid(), Home: UserHome(req.User)}
	ws := DefaultWorkspace("build")
	for _, p := range []string{"_tool/node/keep", "app/app/big", "_temp/x"} {
		p = filepath.Join(ws, p)
		if err := os.MkdirAll(filepath.Dir(p), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, make([]byte, 1000), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	outside := filepath.Join(t.TempDir(), "precious")
	if err := os.WriteFile(outside, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Dir(outside), filepath.Join(ws, "link")); err != nil {
		t.Fatal(err)
	}
	h.busy = true
	if _, err := Clean(context.Background(), h, "build", 0, false, nil); err == nil {
		t.Fatal("cleaned under a running job")
	}
	h.busy = false
	freed, err := Clean(context.Background(), h, "build", 0, false, nil)
	left, _ := os.ReadDir(ws)
	if err != nil || freed != 2000 || len(left) != 1 || gone(filepath.Join(ws, "_tool/node/keep")) || gone(outside) || !h.service.Running {
		t.Fatalf("freed %d, %v, left %v, running %v", freed, err, left, h.service.Running)
	}
	// A job that can swap its work folder must not send root elsewhere.
	if err := os.Rename(ws, ws+".real"); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Dir(outside), ws); err != nil {
		t.Fatal(err)
	}
	if _, err := Clean(context.Background(), h, "build", 0, false, nil); err == nil || gone(outside) || !h.service.Running {
		t.Fatalf("cleaned through a link: %v", err)
	}
	if err := errors.Join(os.Remove(ws), os.Rename(ws+".real", ws)); err != nil {
		t.Fatal(err)
	}
	h.users[req.User] = Account{Name: req.User, UID: os.Getuid() + 1}
	if _, err := Clean(context.Background(), h, "build", 0, false, nil); err == nil || !strings.Contains(err.Error(), "not the work folder") {
		t.Fatalf("a folder of another user = %v", err)
	}
	rec, _ := LoadRecord("build")
	nested := *rec
	nested.Request.Name, nested.Workspace = "nested", filepath.Join(rec.Workspace, "nested")
	if err := nested.save(); err != nil {
		t.Fatal(err)
	}
	if _, err := Clean(context.Background(), h, "build", 0, false, nil); err == nil || !strings.Contains(err.Error(), "shared with the runner nested") {
		t.Fatalf("a shared work folder = %v", err)
	}
	if err := nested.delete(); err != nil {
		t.Fatal(err)
	}
	rec.WorkspaceCreated = false
	if err := rec.save(); err != nil {
		t.Fatal(err)
	}
	if _, err := Clean(context.Background(), h, "build", 0, false, nil); err == nil || !strings.Contains(err.Error(), "existed before setup") {
		t.Fatalf("a folder setup did not create = %v", err)
	}
}

func TestVariablesAndLimits(t *testing.T) {
	h, req := installed(t, "build")
	path := filepath.Join(InstallDir("build"), envFile)
	if err := os.WriteFile(path, []byte("LANG=C.UTF-8\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	read := func() string { data, _ := os.ReadFile(path); return string(data) }
	acct := Account{UID: os.Getuid(), GID: os.Getgid()}
	h.users[req.User] = Account{Name: req.User, UID: acct.UID, GID: acct.GID, Home: UserHome(req.User)}
	req.Env = map[string]string{"CI_MIRROR": "https://a=b", "NO_COLOR": "1"}
	req.CPUPercent, req.MemoryMB = 150, 2048
	rec, err := Reconfigure(context.Background(), h, req, 0, false, nil)
	if err != nil || read() != "LANG=C.UTF-8\nCI_MIRROR=https://a=b\nNO_COLOR=1\n" || rec.Request.CPUPercent != 150 {
		t.Fatalf("reconfigure = %v, .env %q", err, read())
	}
	// Root must not copy another file it was given a second name for.
	secret := filepath.Join(t.TempDir(), "secret")
	if err := errors.Join(os.WriteFile(secret, []byte("hidden"), 0o600), os.Rename(path, path+".real"), os.Link(secret, path)); err != nil {
		t.Skip("no hard links here: ", err)
	}
	req.Env = map[string]string{"NO_COLOR": "2"}
	if _, err := Reconfigure(context.Background(), h, req, 0, false, nil); err == nil || read() != "hidden" {
		t.Fatalf("a hard link was read: %v, .env %q", err, read())
	}
	if err := os.Rename(path+".real", path); err != nil {
		t.Fatal(err)
	}
	if _, err := Reconfigure(context.Background(), h, req, 0, false, nil); err != nil || read() != "LANG=C.UTF-8\nNO_COLOR=2\n" {
		t.Fatalf("change = %v, .env %q", err, read())
	}
	// A link the runner left there is not followed.
	target := filepath.Join(t.TempDir(), "target")
	_ = os.WriteFile(target, []byte("KEEP=1\n"), 0o600)
	_ = os.Remove(path)
	if err := os.Symlink(target, path); err != nil {
		t.Fatal(err)
	}
	if _, err := Reconfigure(context.Background(), h, req, 0, false, nil); err == nil {
		t.Fatal("a linked .env was accepted")
	}
	if data, _ := os.ReadFile(target); string(data) != "KEEP=1\n" {
		t.Fatalf("written through the link: %q", data)
	}
	for _, bad := range []map[string]string{{"PATH": "/x"}, {"GITHUB_TOKEN": "x"}, {"runner_temp": "x"}, {"1A": "x"}, {"A B": "x"}, {"A": "x\nB=y"}, {"": "x"}} {
		if checkEnv(bad) == nil {
			t.Errorf("%v was accepted", bad)
		}
	}
	for _, bad := range [][2]int{{5, 0}, {-1, 0}, {0, 100}, {0, -1}} {
		if checkLimits(bad[0], bad[1]) == nil {
			t.Errorf("limits %v were accepted", bad)
		}
	}
	if limitsSupported("darwin", &req) == nil || limitsSupported("linux", &req) != nil {
		t.Error("limits are for Linux only")
	}
}
