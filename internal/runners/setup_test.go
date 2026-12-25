//go:build linux || darwin

package runners

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
	"io/fs"
	"net"
	"os"
	"os/user"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

type fakeHost struct {
	ran        []string // every RunAs command line
	users      map[string]Account
	staged     []string
	stageHook  func(dir string)
	created    int
	grants     map[string]string
	snapshots  int
	failGrant  bool
	logins     []string
	outbound   []int
	rootless   map[string]bool
	busy       bool
	busyErr    error
	failToken  bool
	registered []string // env passed to config.sh
	service    ServiceState
	dockerAdds int
	deleteErr  error
	released   []string // ReleaseRights calls, by user
	snapshot   func(path string) ACLSnapshot
	restored   map[string]ACLSnapshot // RestoreACL calls: path: prior
}

func newFake() *fakeHost {
	return &fakeHost{users: map[string]Account{}, grants: map[string]string{}, rootless: map[string]bool{}}
}

func (f *fakeHost) OS() string { return "linux" }
func (f *fakeHost) LookupUser(name string) (Account, bool, error) {
	a, ok := f.users[name]
	return a, ok, nil
}
func (f *fakeHost) CreateUser(name, home string) (Account, error) {
	f.created++
	a := Account{Name: name, UID: os.Getuid(), GID: os.Getgid(), Home: home}
	f.users[name] = a
	return a, nil
}
func (f *fakeHost) DeleteUser(a Account) error {
	if f.deleteErr != nil {
		return f.deleteErr
	}
	delete(f.users, a.Name)
	return nil
}
func (f *fakeHost) UserProblems(context.Context, Account) []string { return nil }
func (f *fakeHost) SnapshotACL(p string, _ Account, _ bool) (ACLSnapshot, error) {
	f.snapshots++
	if f.snapshot != nil {
		return f.snapshot(p), nil
	}
	return ACLSnapshot{}, nil
}
func (f *fakeHost) Grant(p string, _ Account, access string, _ ACLSnapshot) error {
	if f.failGrant {
		return errors.New("setfacl failed partway")
	}
	f.grants[p] = access
	return nil
}
func (f *fakeHost) RestoreACL(p string, _ Account, prior ACLSnapshot) error {
	delete(f.grants, p)
	if f.restored == nil {
		f.restored = map[string]ACLSnapshot{}
	}
	f.restored[p] = prior
	return nil
}
func (f *fakeHost) EnableRootless(_ context.Context, a Account) (RootlessState, error) {
	f.dockerAdds++
	if f.rootless[a.Name] {
		return RootlessState{}, nil
	}
	f.rootless[a.Name] = true
	return RootlessState{SubIDs: "100000-165535", Linger: true}, nil
}
func (f *fakeHost) DisableRootless(_ context.Context, a Account, _ RootlessState) error {
	delete(f.rootless, a.Name)
	return nil
}
func (f *fakeHost) RestrictLogins(_ context.Context, users []string) error {
	f.logins = users
	return nil
}
func (f *fakeHost) RestrictOutbound(_ context.Context, uids []int) error {
	f.outbound = uids
	return nil
}
func (f *fakeHost) Controls(context.Context, *Record, Account) []Isolation {
	return []Isolation{{Name: "Interactive login", Available: true, Enforced: true}}
}
func (f *fakeHost) CanAccess(_ context.Context, _ Account, p, mode string) bool {
	if mode == "traverse" {
		return !strings.HasSuffix(p, "locked")
	}
	return mode != "read" || !strings.HasPrefix(p, os.Getenv("HOME")) || f.grants[p] != ""
}
func (f *fakeHost) Docker() (DockerInfo, error) {
	return DockerInfo{Supported: true, Mode: "rootful", Grant: "docker group"}, nil
}
func (f *fakeHost) DockerGroup(_ Account, add bool) (bool, error) {
	if add {
		f.dockerAdds++
	}
	return true, nil
}
func (f *fakeHost) MissingDependencies(*Request) ([]string, error)      { return nil, nil }
func (f *fakeHost) InstallDependencies(context.Context, []string) error { return nil }
func (f *fakeHost) Stage(_ context.Context, dir string, _ runnerpkg.Asset) error {
	if err := os.MkdirAll(filepath.Join(dir, "bin"), 0o755); err != nil {
		return err
	}
	f.staged = append(f.staged, dir)
	if f.stageHook != nil {
		f.stageHook(dir)
	}
	return os.WriteFile(filepath.Join(dir, "config.sh"), []byte("#!/bin/sh\n"), 0o755)
}
func (f *fakeHost) RunAs(_ context.Context, _ Account, _ string, env []string, name string, args ...string) (string, error) {
	f.ran = append(f.ran, name+" "+strings.Join(args, " "))
	if name == "./config.sh" {
		f.registered = append(f.registered, strings.Join(append(env, args...), " "))
		if f.failToken {
			return "Http response code: NotFound from 'POST https://api.github.com/actions/runner-registration' " + strings.TrimPrefix(env[0], "ACTIONS_RUNNER_INPUT_TOKEN="), errors.New("exit 1")
		}
	}
	return "", nil
}
func (f *fakeHost) InstallService(*Record, Account) error {
	f.service = ServiceState{Installed: true, Running: true}
	return nil
}
func (f *fakeHost) RemoveService(string) error { f.service = ServiceState{}; return nil }
func (f *fakeHost) ControlService(_, action string) error {
	f.service.Running = action == "start" || action == "restart"
	return nil
}
func (f *fakeHost) ServiceState(string) (ServiceState, error) { return f.service, nil }
func (f *fakeHost) Busy(*Record, Account) (bool, error)       { return f.busy, f.busyErr }
func (f *fakeHost) Logs(*Record, int) (string, error) {
	return "token AABBCCDDEEFFGGHHIIJJKKLLMMNNO in log", nil
}

func (f *fakeHost) ReleaseRights(a Account) error {
	f.released = append(f.released, a.Name)
	return nil
}

const token = "AAAAABBBBBCCCCCDDDDDEEEEEFFFF"

func setupBase(t *testing.T) Request {
	t.Helper()
	old := Base
	Base = t.TempDir()
	t.Cleanup(func() { Base = old })
	r := valid()
	r.Docker = true
	return r
}

func TestInstallRetryAndRemove(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	h.failToken = true
	var seen []Step
	rec, err := Install(context.Background(), h, req, token, os.Getuid(), func(s Step) { seen = append(seen, s) })
	if err == nil || !strings.Contains(err.Error(), "registration failed") || strings.Contains(err.Error(), token) {
		t.Fatalf("Install error = %v; want a redacted registration failure", err)
	}
	if rec.step(StepRegister).Status != Failed || rec.step(StepUser).Status != Done || len(seen) == 0 {
		t.Fatalf("steps after failure = %+v", rec.Steps)
	}
	for _, dir := range []string{journalDir(), ownerDir(os.Getuid())} {
		data, err := os.ReadFile(filepath.Join(dir, req.Name+".json"))
		if err != nil || strings.Contains(string(data), token) {
			t.Fatalf("journal copy in %s: %v, or it contains the registration token", dir, err)
		}
	}
	if !strings.HasPrefix(h.registered[0], "ACTIONS_RUNNER_INPUT_TOKEN="+token+" --unattended") {
		t.Fatalf("token must travel in the environment, not as an argument: %s", h.registered[0])
	}

	other := req
	other.Labels = []string{"different"}
	if _, err := Install(context.Background(), h, other, token, os.Getuid(), nil); err == nil || !strings.Contains(err.Error(), "different settings") {
		t.Fatalf("conflicting setup accepted: %v", err)
	}
	if _, err := Install(context.Background(), h, req, "", os.Getuid(), nil); err == nil || !strings.Contains(err.Error(), "registration token is needed") {
		t.Fatalf("retry without token: %v", err)
	}
	h.failToken = false
	rec, err = Install(context.Background(), h, req, token, os.Getuid(), nil)
	if err != nil || !rec.Installed || !rec.Complete() || h.created != 1 || h.dockerAdds != 1 {
		t.Fatalf("retry = %v, installed=%v created=%d docker=%d steps=%+v", err, rec.Installed, h.created, h.dockerAdds, rec.Steps)
	}
	if info, err := os.Stat(ownerDir(os.Getuid())); err != nil || info.Mode().Perm() != 0o700 {
		t.Fatalf("owner journal folder must be private: %v %v", info.Mode(), err)
	}
	if info, err := os.Stat(journalDir()); err != nil || info.Mode().Perm() != 0o700 {
		t.Fatalf("authoritative journal folder must be private: %v %v", info.Mode(), err)
	}
	// The owner's copy is for display: editing it must not change what the helper acts on.
	tampered := strings.Replace(mustRead(t, filepath.Join(ownerDir(os.Getuid()), req.Name+".json")), `"workspace_created": true`, `"workspace_created": false`, 1)
	if err := os.WriteFile(filepath.Join(ownerDir(os.Getuid()), req.Name+".json"), []byte(tampered), 0o644); err != nil {
		t.Fatal(err)
	}
	if loaded, err := LoadRecord(req.Name); err != nil || !loaded.WorkspaceCreated || loaded.Workspace == "" {
		t.Fatalf("LoadRecord must read the authoritative journal: %+v %v", loaded, err)
	}
	if _, err := lockRunner("../../etc/x"); err == nil {
		t.Fatal("a runner name with a path must be refused before it reaches the lock path")
	}
	if info, _ := os.Stat(Base); info.Mode().Perm() != 0o755 {
		t.Fatalf("base folder must stay listable for the runner: %v", info.Mode())
	}
	if info, _ := os.Stat(stateDir()); info.Mode().Perm() != 0o711 {
		t.Fatalf("state folder must be traverse-only: %v", info.Mode())
	}
	if list, err := List(); err != nil || len(list) != 1 || list[0].Request.Name != req.Name {
		t.Fatalf("List = %v, %v", list, err)
	}
	if err := Control(context.Background(), h, req.Name, "stop", false, os.Getuid()); err != nil || h.service.Running {
		t.Fatalf("stop = %v", err)
	}
	h.busy = true
	if err := Control(context.Background(), h, req.Name, "restart", false, os.Getuid()); err == nil || !strings.Contains(err.Error(), "running a job") {
		t.Fatalf("busy restart allowed: %v", err)
	}
	if err := Control(context.Background(), h, req.Name, "restart", false, os.Getuid()+1); err == nil || !strings.Contains(err.Error(), "another user") {
		t.Fatalf("other user controlled the runner: %v", err)
	}
	if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{Unregister: true, Token: token, DeleteUser: true, DeleteWorkspace: true}, os.Getuid(), nil); err == nil {
		t.Fatal("removed a busy runner without force")
	}
	h.busy = false
	if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{Unregister: true}, os.Getuid(), nil); err == nil || !strings.Contains(err.Error(), "removal token") {
		t.Fatalf("unregister without a token: %v", err)
	}
	rec, err = Remove(context.Background(), h, req.Name, RemoveOptions{Unregister: true, Token: token, DeleteUser: true, DeleteWorkspace: true}, os.Getuid(), nil)
	if err != nil {
		t.Fatalf("Remove = %v (%+v)", err, rec.Steps)
	}
	if _, ok := h.users[req.User]; ok || h.dockerAdds != 1 || len(h.grants) != 0 {
		t.Fatalf("leftovers: users=%v grants=%v", h.users, h.grants)
	}
	if _, err := LoadRecord(req.Name); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("journal kept after full removal: %v", err)
	}
	if _, err := os.Stat(InstallDir(req.Name)); !errors.Is(err, os.ErrNotExist) {
		t.Fatal("runner files kept")
	}
}

// A runner saved by a version that managed GitHub Enterprise keeps its host:
// it is never resumed, unregistered or looked up, so nothing reaches that host
// or github.com, and it can still be removed from this computer.
func TestLegacyEnterpriseRunner(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	rec, err := Install(context.Background(), h, req, token, os.Getuid(), nil)
	if err != nil {
		t.Fatalf("Install = %v", err)
	}
	for _, legacy := range []Target{{"ghe.example.com", "repo", "octo/app"}, {"github.com", "enterprise", "acme"}} {
		rec.Request.Target = legacy
		if err := rec.save(); err != nil {
			t.Fatal(err)
		}
		loaded, err := LoadRecord(req.Name)
		if err != nil || loaded.Request.Target != legacy {
			t.Fatalf("legacy record = %+v, %v", loaded, err)
		}
		registered := len(h.registered)
		if _, err := Install(context.Background(), h, loaded.Request, token, os.Getuid(), nil); err == nil || !strings.Contains(err.Error(), "migration") || len(h.registered) != registered {
			t.Fatalf("legacy setup resumed: %v", err)
		}
		if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{Unregister: true, Token: token}, os.Getuid(), nil); err == nil || !strings.Contains(err.Error(), "without unregistering") {
			t.Fatalf("legacy unregister allowed: %v", err)
		}
		if _, err := Uninstall(context.Background(), req.Name, RemoveOptions{Unregister: true}, StaticToken(token), nil); err == nil || !strings.Contains(err.Error(), "without unregistering") {
			t.Fatalf("legacy unregister reached the helper: %v", err)
		}
		if _, err := FindRemote(context.Background(), nil, legacy, req.Name); err == nil || !strings.Contains(err.Error(), "migration") {
			t.Fatalf("legacy lookup: %v", err)
		}
	}
	if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{DeleteUser: true, DeleteWorkspace: true}, os.Getuid(), nil); err != nil {
		t.Fatalf("local removal of a legacy runner = %v", err)
	}
}

// A removal that failed at the user step finishes on retry and says the
// workspace it already deleted is gone, not that it is kept.
func TestRemovalRetryAfterUserStepFailed(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	h.deleteErr = errors.New("the profile is in use")
	opts := RemoveOptions{DeleteUser: true, DeleteWorkspace: true}
	if _, err := Remove(context.Background(), h, req.Name, opts, 0, nil); err == nil || !strings.Contains(err.Error(), "in use") {
		t.Fatalf("first removal = %v", err)
	}
	h.deleteErr = nil
	rec, err := Remove(context.Background(), h, req.Name, opts, 0, nil)
	if err != nil {
		t.Fatalf("retry = %v (%+v)", err, rec.Steps)
	}
	if d := rec.step("remove: workspace").Detail; !strings.HasPrefix(d, "Already deleted") {
		t.Fatalf("workspace step on retry: %q", d)
	}
	if _, ok := h.users[req.User]; ok || rec.step("remove: user").Status != Done {
		t.Fatalf("user left after retry: %+v", rec.step("remove: user"))
	}
}

func TestExistingUserIsKeptOnRemoval(t *testing.T) {
	req := setupBase(t)
	req.CreateUser, req.Docker = false, false
	h := newFake()
	h.users[req.User] = Account{Name: req.User, UID: os.Getuid(), GID: os.Getgid()}
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	rec, err := Remove(context.Background(), h, req.Name, RemoveOptions{DeleteUser: true}, 0, nil)
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := h.users[req.User]; !ok || !strings.Contains(rec.step("remove: user").Detail, "existed before") {
		t.Fatalf("pre-existing user deleted or not explained: %+v", rec.Steps)
	}
	if rec.step("remove: unregister").Status != Skipped {
		t.Fatalf("GitHub record should be kept without --unregister: %+v", rec.step("remove: unregister"))
	}
	admin := Account{Name: "boss", UID: 501, Admin: true}
	h.users["boss"] = admin
	req.Name, req.User = "other", "boss"
	if _, err := Install(context.Background(), h, req, token, 0, nil); err == nil || !strings.Contains(err.Error(), "administrator") {
		t.Fatalf("admin account accepted: %v", err)
	}
}

func TestCancelAndLock(t *testing.T) {
	req := setupBase(t)
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	rec, err := Install(ctx, newFake(), req, token, 0, nil)
	if !errors.Is(err, context.Canceled) || rec.step(StepUser).Status != Cancelled {
		t.Fatalf("cancelled install = %v %+v", err, rec.Steps)
	}
	unlock, err := lockRunner(req.Name)
	if err != nil {
		t.Fatal(err)
	}
	defer unlock()
	if _, err := Install(context.Background(), newFake(), req, token, 0, nil); err == nil || !strings.Contains(err.Error(), "in progress") {
		t.Fatalf("concurrent operation allowed: %v", err)
	}
}

func TestGrantProblem(t *testing.T) {
	setupBase(t)
	me, err := user.Current()
	if err != nil {
		t.Fatal(err)
	}
	// Not t.TempDir: macOS keeps it under /private, which is never grantable.
	wd, _ := os.Getwd()
	home, err := os.MkdirTemp(wd, "grant-home-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(home) })
	me.HomeDir = home
	for _, d := range []string{"project", ".ssh", ".config/github-runner-manager"} {
		if err := os.MkdirAll(filepath.Join(home, d), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	if got, err := GrantProblem(filepath.Join(home, "project"), me); err != nil || got == "" {
		t.Fatalf("own project folder refused: %v", err)
	}
	link := filepath.Join(home, "etc-link")
	if err := os.Symlink("/etc", link); err != nil {
		t.Fatal(err)
	}
	for path, want := range map[string]string{
		link:                           "system location",
		home:                           "not the whole home",
		filepath.Join(home, ".ssh"):    "credentials",
		filepath.Join(home, ".config"): "credentials",
		filepath.Join(home, "missing"): "no such file",
		"/Users/somebody-else/x":       "no such file",
	} {
		if _, err := GrantProblem(path, me); err == nil || !strings.Contains(err.Error(), want) {
			t.Errorf("GrantProblem(%s) = %v; want %q", path, err, want)
		}
	}
	old := Base
	Base = "/opt/github-runner-manager"
	defer func() { Base = old }()
	if err := checkPathSyntax("/opt"); err == nil || !strings.Contains(err.Error(), "own files") {
		t.Errorf("a parent of the manager's folder (every runner's credentials) was accepted: %v", err)
	}
}

func TestDispatchAndProtocol(t *testing.T) {
	setupBase(t)
	if r := Dispatch(context.Background(), newFake(), HelperRequest{Op: "shell"}, 0, nil); r.Error != "unknown helper operation" {
		t.Fatalf("unknown op = %+v", r)
	}
	if r := Dispatch(context.Background(), newFake(), HelperRequest{Op: "install"}, 0, nil); r.Error == "" {
		t.Fatal("install without settings accepted")
	}
	h := newFake()
	req := valid()
	if r := Dispatch(context.Background(), h, HelperRequest{Op: "install", Request: &req, Token: token}, 0, nil); r.Error != "" {
		t.Fatal(r.Error)
	}
	if r := Dispatch(context.Background(), h, HelperRequest{Op: "logs", Name: req.Name}, 0, nil); strings.Contains(r.Text, "AABBCCDDEEFFGGHHIIJJKKLLMMNNO") {
		t.Fatalf("logs not redacted: %s", r.Text)
	}

	client, server := net.Pipe()
	go func() {
		var got HelperRequest
		_ = json.NewDecoder(server).Decode(&got)
		enc := json.NewEncoder(server)
		_ = enc.Encode(message{Step: &Step{Name: StepUser, Status: Done}})
		_ = enc.Encode(message{Result: &HelperResult{Text: got.Op}})
	}()
	var steps []Step
	res, err := exchange(client, HelperRequest{Op: "logs"}, func(s Step) { steps = append(steps, s) })
	if err != nil || res.Text != "logs" || len(steps) != 1 {
		t.Fatalf("exchange = %+v %v %v", res, err, steps)
	}

	dir := t.TempDir()
	if err := os.Chmod(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	ln, err := net.Listen("unix", filepath.Join(dir, "s"))
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()
	if _, err := socketOwner(filepath.Join(dir, "s")); err == nil || !strings.Contains(err.Error(), "private folder") {
		t.Fatalf("socket in a shared folder accepted: %v", err)
	}
	if err := os.Chmod(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	if uid, err := socketOwner(filepath.Join(dir, "s")); err != nil || uid != os.Getuid() {
		t.Fatalf("socketOwner = %d %v", uid, err)
	}
	if got := shellQuote([]string{"/Applications/My App.app/x", "it's"}); got != `'/Applications/My App.app/x' 'it'\''s'` {
		t.Fatalf("shellQuote = %s", got)
	}
	if got := appleScriptString(`a "b" \c`); got != `"a \"b\" \\c"` {
		t.Fatalf("appleScriptString = %s", got)
	}
}

func mustRead(t *testing.T, path string) string {
	t.Helper()
	data, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	return string(data)
}

func TestTrustedExecutable(t *testing.T) {
	dir, err := os.MkdirTemp(".", "exe-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	exe, _ := filepath.Abs(filepath.Join(dir, "ghrunner"))
	if err := os.WriteFile(exe, nil, 0o775); err != nil {
		t.Fatal(err)
	}
	_ = os.Chmod(exe, 0o775) // umask may have dropped the group bit
	if err := trustedExecutable(exe, os.Getuid()); err == nil {
		t.Fatal("a group-writable binary was trusted for elevation")
	}
	_ = os.Chmod(exe, 0o755)
	err = trustedExecutable(exe, os.Getuid())
	if runtime.GOOS == "linux" && os.Getuid() != 0 && err == nil {
		t.Fatal("on Linux the elevated binary must belong to root")
	}
}

func TestParseIDNeverDefaultsToRoot(t *testing.T) {
	for _, bad := range []string{"", "x", "-1", "4294967296"} {
		if n, err := parseID(bad); err == nil {
			t.Errorf("parseID(%q) = %d; want an error, never a silent 0 (root)", bad, n)
		}
	}
	if n, err := parseID("1001"); err != nil || n != 1001 {
		t.Errorf("parseID(1001) = %d, %v", n, err)
	}
}

// Two runners share one user, its Docker access and a folder grant. Removing
// the first keeps everything the second needs and hands over ownership; the
// last removal undoes it all.
func TestSharedUser(t *testing.T) {
	first := setupBase(t)
	shared := rootFolder(t)
	first.Folders = []FolderGrant{{Path: shared, Access: ReadWrite}}
	first.Outbound = OutboundWeb
	h := newFake()
	if _, err := Install(context.Background(), h, first, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	second := first
	second.Name, second.CreateUser = "build-02", false
	second.Folders = []FolderGrant{{Path: shared, Access: ReadOnly}}
	mismatch := second
	mismatch.Outbound = ""
	if _, err := Install(context.Background(), h, mismatch, token, 0, nil); err == nil || !strings.Contains(err.Error(), "separate user") {
		t.Fatalf("a different outbound policy on a shared user was accepted: %v", err)
	}
	if err := os.Remove(filepath.Join(journalDir(), mismatch.Name+".json")); err != nil {
		t.Fatal(err)
	}
	_ = os.Remove(filepath.Join(ownerDir(0), mismatch.Name+".json"))
	if _, err := Install(context.Background(), h, second, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	if h.grants[shared] != ReadWrite {
		t.Fatalf("a read-only runner took write access away from build-01: %v", h.grants)
	}
	if h.snapshots != 1 || len(h.logins) != 1 || len(h.outbound) != 1 {
		t.Fatalf("shared path snapshotted %d times (want once), logins %v, outbound %v", h.snapshots, h.logins, h.outbound)
	}
	plan, err := PlanRemoval(first.Name, RemoveOptions{DeleteUser: true})
	if err != nil || !strings.Contains(fmt.Sprint(plan), "other runners use it (build-02)") {
		t.Fatalf("removal plan does not explain the shared user: %v %v", plan, err)
	}
	rec, err := Remove(context.Background(), h, first.Name, RemoveOptions{DeleteUser: true, DeleteWorkspace: true}, 0, nil)
	if err != nil {
		t.Fatalf("Remove first = %v %+v", err, rec.Steps)
	}
	if _, ok := h.users[first.User]; !ok || !h.rootless[first.User] || h.grants[shared] != ReadOnly {
		t.Fatalf("second runner lost its user, Docker or read access: users=%v rootless=%v grants=%v", h.users, h.rootless, h.grants)
	}
	if len(h.logins) != 1 || len(h.outbound) != 1 {
		t.Fatalf("policies dropped while build-02 still needs them: %v %v", h.logins, h.outbound)
	}
	heir, err := LoadRecord(second.Name)
	if err != nil || !heir.UserCreated || heir.Rootless == nil || heir.Rootless.SubIDs == "" {
		t.Fatalf("ownership not handed over: %+v %v", heir, err)
	}
	if priors, _ := loadPriors(first.User); len(priors) == 0 {
		t.Fatal("original permissions forgotten while build-02 still has access")
	}
	if _, err := Remove(context.Background(), h, second.Name, RemoveOptions{DeleteUser: true, DeleteWorkspace: true}, 0, nil); err != nil {
		t.Fatal(err)
	}
	if _, ok := h.users[first.User]; ok || h.rootless[first.User] || len(h.grants) != 0 || len(h.logins) != 0 || len(h.outbound) != 0 {
		t.Fatalf("leftovers after the last runner: users=%v rootless=%v grants=%v logins=%v outbound=%v", h.users, h.rootless, h.grants, h.logins, h.outbound)
	}
	if _, err := os.Stat(priorsPath(first.User)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("saved permissions kept after the last runner: %v", err)
	}
}

// A grant that fails partway is already in the journal and its original
// permissions are saved, so removal can undo the partial change.
func TestPartialGrantIsUndone(t *testing.T) {
	req := setupBase(t)
	dir := rootFolder(t)
	req.Folders = []FolderGrant{{Path: dir, Access: ReadOnly}}
	h := newFake()
	h.failGrant = true
	rec, err := Install(context.Background(), h, req, token, 0, nil)
	if err == nil || rec.step(StepFolders).Status != Failed {
		t.Fatalf("failed grant not reported: %v", err)
	}
	if len(rec.Grants) != 1 || rec.Grants[0].Path != dir {
		t.Fatalf("partial grant not journaled: %+v", rec.Grants)
	}
	if priors, _ := loadPriors(req.User); len(priors) != 1 {
		t.Fatalf("original permissions not saved before the change: %v", priors)
	}
	h.failGrant = false
	h.grants[dir] = "partial"
	if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{}, 0, nil); err != nil {
		t.Fatal(err)
	}
	if len(h.grants) != 0 {
		t.Fatalf("partial grant left behind: %v", h.grants)
	}
}

func TestBusyGuards(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	h.busy = true
	if _, err := Repair(context.Background(), h, req.Name, 0, false, nil); err == nil || !strings.Contains(err.Error(), "running a job") {
		t.Fatalf("repair of a busy runner allowed: %v", err)
	}
	if _, err := Repair(context.Background(), h, req.Name, 0, true, nil); err != nil {
		t.Fatalf("forced repair refused: %v", err)
	}
	h.busy, h.busyErr = false, errors.New("pgrep missing")
	if err := Control(context.Background(), h, req.Name, "stop", false, 0); err == nil || !strings.Contains(err.Error(), "could not tell") {
		t.Fatalf("stop with unknown job state allowed: %v", err)
	}
	if err := Control(context.Background(), h, req.Name, "disable", false, 0); err != nil {
		t.Fatalf("disable does not interrupt a job and must not need force: %v", err)
	}
}

func TestReadRequestBounds(t *testing.T) {
	send := func(payload []byte) error {
		client, server := net.Pipe()
		go func() { _, _ = client.Write(payload); _ = client.Close() }()
		_, _, err := readRequest(server)
		return err
	}
	if err := send(append(make([]byte, maxRequest+10), '\n')); err == nil || !strings.Contains(err.Error(), "oversized") {
		t.Fatalf("oversized request accepted: %v", err)
	}
	if err := send([]byte(`{"v":1,"op":"logs"}` + "\n")); err == nil || !strings.Contains(err.Error(), "different versions") {
		t.Fatalf("old protocol accepted: %v", err)
	}
	if err := send([]byte(fmt.Sprintf(`{"v":%d,"op":"logs"}`, helperProtocol) + "\n")); err != nil {
		t.Fatal(err)
	}
}

func TestUnionPerm(t *testing.T) {
	for _, c := range [][3]string{{"rX", "rw-", "rwX"}, {"--x", "r--", "rx"}, {"rwX", "", "rwX"}, {"r-x", "rX", "rx"}} {
		if got := unionPerm(c[0], c[1]); got != c[2] {
			t.Errorf("unionPerm(%q, %q) = %q; want %q", c[0], c[1], got, c[2])
		}
	}
}

// rootFolder returns an existing root-owned folder a runner may be granted.
// The fake host never changes it.
func rootFolder(t *testing.T) string {
	for _, d := range []string{"/opt", "/srv", "/mnt"} {
		if info, err := os.Stat(d); err == nil && info.IsDir() && ownerOf(info) == 0 {
			return d
		}
	}
	t.Skip("no root-owned folder outside system locations on this host")
	return ""
}

func TestUpdateAndRollback(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	old := releaseFor
	t.Cleanup(func() { releaseFor = old })
	releaseFor = func(_ context.Context, v string) (runnerpkg.Asset, error) { return runnerpkg.Asset{Version: v}, nil }
	install := InstallDir(req.Name)
	if err := os.WriteFile(filepath.Join(install, ".runner"), []byte("registration"), 0o600); err != nil {
		t.Fatal(err)
	}
	marker := func(name string) string { b, _ := os.ReadFile(filepath.Join(install, "bin", name)); return string(b) }
	_ = os.WriteFile(filepath.Join(install, "bin", "v"), []byte("pinned"), 0o644)
	_ = os.MkdirAll(filepath.Join(install, "externals"), 0o755)

	h.busy = true
	if _, err := UpdateRunner(context.Background(), h, req.Name, "9.9.9", 0, false, nil); err == nil || !strings.Contains(err.Error(), "running a job") {
		t.Fatalf("update of a busy runner allowed: %v", err)
	}
	h.busy = false
	h.stageHook = func(dir string) {
		_ = os.MkdirAll(filepath.Join(dir, "externals"), 0o755)
		_ = os.WriteFile(filepath.Join(dir, "bin", "v"), []byte("new"), 0o644)
	}
	rec, err := UpdateRunner(context.Background(), h, req.Name, "9.9.9", 0, false, nil)
	if err != nil {
		t.Fatal(err)
	}
	if rec.Version != "9.9.9" || rec.PreviousVersion != runnerpkg.Version || marker("v") != "new" || !h.service.Running {
		t.Fatalf("after update: %+v %q running=%v", rec, marker("v"), h.service.Running)
	}
	if b, _ := os.ReadFile(filepath.Join(install, ".runner")); string(b) != "registration" {
		t.Fatal("the registration must survive an update")
	}
	if loaded, _ := LoadRecord(req.Name); loaded.Version != "9.9.9" {
		t.Fatal("the journal must record the new version")
	}
	rec, err = RollbackRunner(context.Background(), h, req.Name, 0, false, nil)
	if err != nil {
		t.Fatal(err)
	}
	if rec.Version != runnerpkg.Version || rec.PreviousVersion != "9.9.9" || marker("v") != "pinned" {
		t.Fatalf("after rollback: %+v %q", rec, marker("v"))
	}
	if _, err := os.Stat(filepath.Join(install, "bin.9.9.9")); err != nil {
		t.Fatal("the rolled-back version must stay available to roll forward")
	}
	if _, err := UpdateRunner(context.Background(), h, req.Name, "", 0, false, nil); err != nil {
		t.Fatal("updating to the current version is a no-op:", err)
	}
}

func TestReconfigureInPlace(t *testing.T) {
	req := setupBase(t)
	dir := rootFolder(t)
	req.Folders = []FolderGrant{{Path: dir, Access: ReadWrite}}
	req.Docker = true
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	if h.grants[dir] != ReadWrite || !h.rootless[req.User] {
		t.Fatalf("setup: grants=%v rootless=%v", h.grants, h.rootless)
	}

	want := req
	want.User = "someone-else"
	if _, err := Reconfigure(context.Background(), h, want, 0, false, nil); err == nil || !strings.Contains(err.Error(), "clone the runner") {
		t.Fatalf("a new user needs a new runner: %v", err)
	}

	want = req
	want.Folders = []FolderGrant{{Path: dir, Access: ReadOnly}}
	want.Docker = false
	want.Labels = []string{"gpu"}
	want.StartAtBoot = !req.StartAtBoot
	rec, err := Reconfigure(context.Background(), h, want, 0, false, nil)
	if err != nil {
		t.Fatal(err)
	}
	if h.grants[dir] != ReadOnly || h.rootless[req.User] || rec.Rootless != nil {
		t.Fatalf("old access and Docker were not undone: grants=%v rootless=%v", h.grants, h.rootless)
	}
	if !rec.Complete() || rec.Request.Labels[0] != "gpu" || rec.Request.StartAtBoot == req.StartAtBoot {
		t.Fatalf("journal not updated: %+v", rec.Request)
	}

	want.Folders = nil
	if _, err := Reconfigure(context.Background(), h, want, 0, false, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{}, 0, nil); err != nil {
		t.Fatal(err)
	}
	if len(h.grants) != 0 {
		t.Fatalf("leftover grants after reconfigure and removal: %v", h.grants)
	}
}

func TestCloneRequest(t *testing.T) {
	req := setupBase(t)
	req.Labels = []string{"gpu"}
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	c, err := CloneRequest(req.Name, "build-02")
	if err != nil {
		t.Fatal(err)
	}
	if c.Name != "build-02" || c.Workspace != "" || c.Labels[0] != "gpu" || c.Target != req.Target {
		t.Fatalf("clone settings: %+v", c)
	}
	if req.User == DefaultUser(req.Name) && c.User != DefaultUser("build-02") {
		t.Fatalf("a dedicated user is not shared with the clone: %s", c.User)
	}
	// Names cut to the same user name must still get a user each.
	long := req
	long.Name = "build-with-a-very-long-runner-name"
	long.User, long.CreateUser = DefaultUser(long.Name), true
	if _, err := Install(context.Background(), h, long, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	users := map[string]bool{long.User: true}
	for _, name := range []string{long.Name + "-2", long.Name + "-3"} {
		c, err := CloneRequest(long.Name, name)
		if err != nil || users[c.User] {
			t.Fatalf("clone %s: user %q, %v", name, c.User, err)
		}
		users[c.User] = true
	}
	if _, err := CloneRequest(req.Name, req.Name); err == nil {
		t.Fatal("a clone must have a new name")
	}
}

// A user created under a name of its own is shared with the clone, not created again.
func TestCloneSharesCustomUser(t *testing.T) {
	req := setupBase(t)
	req.User = "github"
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"build-01-2", "build-01-3"} {
		c, err := CloneRequest(req.Name, name)
		if err != nil || c.User != "github" || c.CreateUser {
			t.Fatalf("clone %s: %+v, %v", name, c, err)
		}
		if _, err := Install(context.Background(), h, c, token, 0, nil); err != nil {
			t.Fatalf("install %s: %v", name, err)
		}
	}
	if _, err := Remove(context.Background(), h, "build-01-3", RemoveOptions{DeleteUser: true, DeleteWorkspace: true}, 0, nil); err != nil {
		t.Fatal(err)
	}
	if _, ok := h.users["github"]; !ok {
		t.Fatal("removing a copy deleted the shared user")
	}
}

// A runner removed with its workspace kept leaves its record behind; adding it
// again must reinstall it, not replay the old steps as done.
func TestReinstallAfterRemoveKeepingWorkspace(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	const owner = 0 // root, as on a server; a non-root owner may not reuse its own account
	if _, err := Install(context.Background(), h, req, token, owner, nil); err != nil {
		t.Fatal(err)
	}
	rec, err := Remove(context.Background(), h, req.Name, RemoveOptions{Unregister: true, Token: token}, owner, nil)
	if err != nil || rec.Installed || rec.Registered {
		t.Fatalf("remove = %v, installed=%v registered=%v", err, rec.Installed, rec.Registered)
	}
	if _, err := LoadRecord(req.Name); err != nil {
		t.Fatalf("record of a kept workspace must stay: %v", err)
	}
	rec, err = Install(context.Background(), h, req, token, owner, nil)
	// config.sh runs three times: register, remove, register again.
	if err != nil || !rec.Installed || !rec.Registered || len(h.registered) != 3 {
		t.Fatalf("reinstall = %v, installed=%v registered=%v config.sh runs=%d", err, rec.Installed, rec.Registered, len(h.registered))
	}
	if _, err := os.Stat(InstallDir(req.Name)); err != nil {
		t.Fatalf("reinstall left no runner files: %v", err)
	}
	for _, s := range rec.Steps {
		if strings.HasPrefix(s.Name, "remove: ") {
			t.Fatalf("old removal step kept after reinstall: %+v", s)
		}
	}
}

func TestRemovalState(t *testing.T) {
	step := func(name, s string) Step { return Step{Name: name, Status: s} }
	for _, c := range []struct {
		name      string
		steps     []Step
		installed bool
		want      removalState
	}{
		{"never removed", []Step{step(StepUser, Done)}, true, removalNone},
		{"removed", []Step{step(StepUser, Done), step("remove: runner files", Done), step("remove: workspace", Skipped)}, false, removalDone},
		{"stopped partway", []Step{step("remove: stop service", Done), step("remove: runner files", Failed)}, false, removalUnfinished},
		{"steps done, not saved as removed", []Step{step("remove: runner files", Done)}, true, removalUnfinished},
	} {
		if got := (&Record{Steps: c.steps, Installed: c.installed}).removal(); got != c.want {
			t.Errorf("%s: removal() = %d, want %d", c.name, got, c.want)
		}
	}
	req := setupBase(t)
	rec := &Record{Request: req, Steps: []Step{step("remove: runner files", Failed)}}
	if err := rec.save(); err != nil {
		t.Fatal(err)
	}
	if _, err := Install(context.Background(), newFake(), req, token, 0, nil); err == nil || !strings.Contains(err.Error(), "did not finish") {
		t.Fatalf("setup over an unfinished removal: %v", err)
	}
}

// Force removes a runner although steps fail, and says what stays.
func TestForcedRemovalGoesOnAfterFailures(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	h.failToken, h.busy = true, true
	h.deleteErr = errors.New("the user has running processes")
	opts := RemoveOptions{Unregister: true, Token: token, DeleteUser: true, DeleteWorkspace: true}
	if _, err := Remove(context.Background(), h, req.Name, opts, 0, nil); err == nil || !strings.Contains(err.Error(), "running a job") {
		t.Fatalf("busy removal without force = %v", err)
	}
	h.busy = false
	if _, err := Remove(context.Background(), h, req.Name, opts, 0, nil); err == nil || !strings.Contains(err.Error(), "GitHub removal failed") {
		t.Fatalf("removal without force = %v", err)
	}
	opts.Force = true
	rec, err := Remove(context.Background(), h, req.Name, opts, 0, nil)
	if err != nil {
		t.Fatalf("forced removal = %v (%+v)", err, rec.Steps)
	}
	left := strings.Join(rec.Left, "\n")
	if len(rec.Left) != 2 || !strings.Contains(left, "unregister: GitHub removal failed") || !strings.Contains(left, "running processes") || strings.Contains(left, token) {
		t.Fatalf("left = %q", rec.Left)
	}
	if !gone(InstallDir(req.Name)) || !gone(DefaultWorkspace(req.Name)) || h.service.Installed {
		t.Fatal("forced removal left files or the service")
	}
	// The user setup created is still there, so its record stays and the name can be set up again.
	kept, err := LoadRecord(req.Name)
	if err != nil || !kept.removed() || !kept.UserCreated || kept.HasRegistration() {
		t.Fatalf("record = %+v, %v", kept, err)
	}
	h.failToken = false
	rec, err = Install(context.Background(), h, req, token, 0, nil)
	if last := h.registered[len(h.registered)-1]; err != nil || !rec.Registered || rec.Left != nil || !strings.HasSuffix(last, " --replace") {
		t.Fatalf("setup after a forced removal = %v, ran %q", err, last)
	}
}

// A runner removed without its work folder and user stays listed for them; removing it again clears it.
func TestRemovingAgainClearsTheEntry(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	rec, err := Remove(context.Background(), h, req.Name, RemoveOptions{}, 0, nil)
	if err != nil || len(rec.keptBySetup()) != 2 || rec.Left != nil {
		t.Fatalf("first removal = %+v, %v", rec, err)
	}
	if _, err := LoadRecord(req.Name); err != nil {
		t.Fatalf("the entry must stay for the kept folder and user: %v", err)
	}
	rec, err = Remove(context.Background(), h, req.Name, RemoveOptions{}, 0, nil)
	if err != nil || len(rec.Left) != 2 || gone(DefaultWorkspace(req.Name)) {
		t.Fatalf("second removal = %+v, %v", rec, err)
	}
	if _, err := LoadRecord(req.Name); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("the entry is still there: %v", err)
	}
}

func TestForcedRemovalOfADamagedRecord(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	journal := filepath.Join(journalDir(), req.Name+".json")
	if err := os.WriteFile(journal, []byte("{"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{}, 0, nil); err == nil || !strings.Contains(err.Error(), "damaged") {
		t.Fatalf("without force = %v", err)
	}
	if _, err := Remove(context.Background(), h, "other", RemoveOptions{Force: true}, 0, nil); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("unknown runner = %v", err)
	}
	rec, err := Remove(context.Background(), h, req.Name, RemoveOptions{Force: true}, 0, nil)
	if err != nil || len(rec.Left) != 1 || h.service.Installed || !gone(InstallDir(req.Name)) || gone(DefaultWorkspace(req.Name)) {
		t.Fatalf("forced = %v, %+v", err, rec)
	}
	if all, err := ListStrict(); err != nil || len(all) != 0 || gone(journal+".damaged") {
		t.Fatalf("shared changes are still refused: %v %v", all, err)
	}
}
