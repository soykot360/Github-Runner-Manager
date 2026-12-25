//go:build linux || darwin

package runners

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

func installed(t *testing.T, name string) (*fakeHost, Request) {
	t.Helper()
	req := setupBase(t)
	req.Name, req.User = name, DefaultUser(name)
	h := newFake()
	if _, err := Install(context.Background(), h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	return h, req
}

func TestRename(t *testing.T) {
	h, req := installed(t, "build")
	ctx := context.Background()
	if err := os.WriteFile(filepath.Join(DefaultWorkspace("build"), "cache"), []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := saveToolState(ToolState{Attached: []AttachedTool{{Runner: "build", Tool: "node"}, {Runner: "other", Tool: "go"}}, Pins: []ToolPin{{Runner: "build"}}}); err != nil {
		t.Fatal(err)
	}
	rec, _ := LoadRecord("build")
	want, err := RenamedWith(rec, "web")
	if err != nil {
		t.Fatal(err)
	}
	h.busy = true
	if _, err := Rename(ctx, h, "build", want, token, token, 0, false, nil); err == nil || !strings.Contains(err.Error(), "running a job") {
		t.Fatalf("busy rename = %v", err)
	}
	h.busy = false
	if _, err := Rename(ctx, h, "build", want, token, "", 0, false, nil); err == nil || !strings.Contains(err.Error(), "removal token") {
		t.Fatalf("rename without a removal token = %v", err)
	}
	sneaky := want
	sneaky.User = "someone"
	if _, err := Rename(ctx, h, "build", sneaky, token, token, 0, false, nil); err == nil || !strings.Contains(err.Error(), "only the name") {
		t.Fatalf("a rename changed the user: %v", err)
	}
	if _, err := Rename(ctx, h, "build", want, token, token, 12345, false, nil); err == nil || !strings.Contains(err.Error(), "another user") {
		t.Fatalf("someone else's runner = %v", err)
	}
	// GitHub refuses: the runner goes on under its old name.
	h.failToken = true
	if _, err := Rename(ctx, h, "build", want, token, token, 0, false, nil); err == nil || strings.Contains(err.Error(), token) || !h.service.Running {
		t.Fatalf("refused rename = %v, running %v", err, h.service.Running)
	}
	if rec, err := LoadRecord("build"); err != nil || !rec.HasRegistration() || !rec.Complete() {
		t.Fatalf("after a refusal: %+v, %v", rec, err)
	}
	h.failToken = false
	next, err := Rename(ctx, h, "build", want, token, token, 0, false, nil)
	moved, _ := filepath.EvalSymlinks(DefaultWorkspace("web")) // macOS keeps temporary folders behind a link
	if err != nil || !next.Registered || !next.Complete() || next.Request.User != req.User || next.Workspace != moved || !next.UserCreated || !next.WorkspaceCreated {
		t.Fatalf("rename = %v, %+v", err, next)
	}
	if h.created != 1 || !gone(InstallDir("build")) || !gone(DefaultWorkspace("build")) || gone(filepath.Join(DefaultWorkspace("web"), "cache")) {
		t.Fatal("the user or files did not move with the runner")
	}
	if _, err := LoadRecord("build"); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the old record stayed: %v", err)
	}
	if st, err := LoadToolState(); err != nil || st.Attached[0].Runner != "web" || st.Attached[1].Runner != "other" || st.Pins[0].Runner != "web" {
		t.Fatalf("toolchains = %+v, %v", st, err)
	}
	if last := h.registered[len(h.registered)-1]; !strings.Contains(last, "--name web") {
		t.Fatalf("registered with %q", last)
	}
	// A clone of the renamed runner still gets a user of its own.
	if c, err := CloneRequest("web", "web-2"); err != nil || c.User != DefaultUser("web-2") || !c.CreateUser {
		t.Fatalf("clone = %+v, %v", c, err)
	}
	if _, err := Remove(ctx, h, "web", RemoveOptions{Unregister: true, Token: token, DeleteUser: true, DeleteWorkspace: true}, 0, nil); err != nil || len(h.users) != 0 {
		t.Fatalf("removing the renamed runner = %v, users %v", err, h.users)
	}
}

func TestRenameChecksTheNewName(t *testing.T) {
	h, _ := installed(t, "build")
	rec, _ := LoadRecord("build")
	for _, to := range []string{"build", "BUILD", "", "../x", "a b", strings.Repeat("x", 80)} {
		if _, err := RenamedWith(rec, to); err == nil {
			t.Errorf("%q was accepted", to)
		}
	}
	want, _ := RenamedWith(rec, "web")
	if err := os.MkdirAll(DefaultWorkspace("web"), 0o755); err != nil {
		t.Fatal(err)
	}
	if _, err := Rename(context.Background(), h, "build", want, token, token, 0, true, nil); err == nil || !strings.Contains(err.Error(), "already exists") || !h.service.Running {
		t.Fatalf("rename over a folder = %v", err)
	}
}

// A failure after the files moved leaves a normal unfinished setup under the
// new name, and a stopped runner stays stopped.
func TestRenameIsFinishedByRetry(t *testing.T) {
	h, _ := installed(t, "build")
	h.service.Running = false
	rec, _ := LoadRecord("build")
	want, _ := RenamedWith(rec, "web")
	h.failToken = true
	next, err := Rename(context.Background(), h, "build", want, token, "", 0, true, nil)
	if err == nil || !strings.Contains(err.Error(), "is now named web") || next.Registered {
		t.Fatalf("rename = %v, %+v", err, next)
	}
	h.failToken = false
	if rec, err := Install(context.Background(), h, want, token, 0, nil); err != nil || !rec.Complete() {
		t.Fatalf("retry = %v", err)
	}
	h.service.Running = false
	rec, _ = LoadRecord("web")
	want, _ = RenamedWith(rec, "web-1")
	if _, err := Rename(context.Background(), h, "web", want, token, token, 0, false, nil); err != nil || h.service.Running {
		t.Fatalf("a stopped runner was started: %v", err)
	}
}

func TestPlanScale(t *testing.T) {
	h, req := installed(t, "build")
	add := func(name string, labels ...string) {
		t.Helper()
		r := req
		r.Name, r.User = name, DefaultUser(name)
		if labels != nil {
			r.Labels = labels
		}
		if _, err := Install(context.Background(), h, r, token, 0, nil); err != nil {
			t.Fatal(err)
		}
	}
	plan := func(name string, jobs int) string {
		t.Helper()
		p, err := PlanScale(name, jobs)
		if err != nil {
			return err.Error()
		}
		var added []string
		for _, r := range p.Add {
			added = append(added, r.Name)
		}
		return strings.Join(added, ",") + "|" + strings.Join(p.Remove, ",") + "|" + p.Rename
	}
	check := func(name string, jobs int, want string) {
		t.Helper()
		if got := plan(name, jobs); got != want && (want == "" || !strings.Contains(got, want)) {
			t.Fatalf("%s for %d jobs: %q, want %q", name, jobs, got, want)
		}
	}
	check("build", 1, "||")
	check("build", 3, "build-2,build-3||build-1")
	check("build", 0, "from 1 to 16")
	check("build", 17, "from 1 to 16")
	add("build-2", "other") // takes other jobs: not a copy, but its name is taken
	check("build", 2, "build-3||build-1")
	add("build-3")
	add("build-4")
	check("build", 1, "|build-4,build-3|")
	check("build", 2, "|build-4|build-1")
	check("build-3", 2, "is a copy of build")
	rec, _ := LoadRecord("build")
	want, _ := RenamedWith(rec, "build-1")
	if _, err := Rename(context.Background(), h, "build", want, token, token, 0, false, nil); err != nil {
		t.Fatal(err)
	}
	check("build-1", 3, "||")
	check("build-1", 4, "build-5||")
	check("build-1", 1, "|build-4,build-3|")
	check("build-3", 2, "is a copy of build-1")
}

// GitHub's own update leaves bin and externals as absolute links into the folder that a rename moves.
func TestRenameOfASelfUpdatedRunner(t *testing.T) {
	h, _ := installed(t, "build")
	dir := InstallDir("build")
	for _, d := range swapped {
		_ = os.RemoveAll(filepath.Join(dir, d))
		if err := os.MkdirAll(filepath.Join(dir, d+".2.999.0"), 0o700); err != nil {
			t.Fatal(err)
		}
		if err := os.Symlink(filepath.Join(dir, d+".2.999.0"), filepath.Join(dir, d)); err != nil {
			t.Fatal(err)
		}
	}
	rec, _ := LoadRecord("build")
	want, _ := RenamedWith(rec, "web")
	want.Replace = true
	next, err := Rename(context.Background(), h, "build", want, token, token, 0, false, nil)
	if err != nil || next.Version != "2.999.0" || next.Request.Replace {
		t.Fatalf("rename = %+v, %v", next, err)
	}
	for _, d := range swapped {
		if info, err := os.Lstat(filepath.Join(InstallDir("web"), d)); err != nil || !info.IsDir() {
			t.Fatalf("%s = %v, %v", d, info, err)
		}
	}
	if err := os.Symlink("/etc", filepath.Join(InstallDir("web"), "x")); err != nil {
		t.Fatal(err)
	}
	_ = os.RemoveAll(filepath.Join(InstallDir("web"), "bin"))
	if err := os.Symlink("/etc/bin.1", filepath.Join(InstallDir("web"), "bin")); err != nil {
		t.Fatal(err)
	}
	if _, err := settleVersion(InstallDir("web")); err == nil {
		t.Fatal("a link out of the folder was followed")
	}
}

// Power fails after the folders moved: the next operation puts them back, with the work in them.
func TestRenameCutOffIsPutBack(t *testing.T) {
	_, _ = installed(t, "build")
	rec, _ := LoadRecord("build")
	work := filepath.Join(DefaultWorkspace("build"), "cache")
	if err := os.WriteFile(work, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	rec.RenamingTo = "web"
	moves, _ := renameMoves(rec, "web")
	for _, m := range moves {
		if err := os.Rename(m[0], m[1]); err != nil {
			t.Fatal(err)
		}
	}
	if err := errors.Join(rec.save(), settleRename("build")); err != nil || gone(work) || gone(InstallDir("build")) || !gone(InstallDir("web")) {
		t.Fatalf("put back = %v", err)
	}
	// Cut off later, once the new record was saved: only the old record goes.
	rec, _ = LoadRecord("build")
	next := *rec
	next.Request.Name = "web"
	rec.RenamingTo = "web"
	if err := errors.Join(next.save(), rec.save()); err != nil {
		t.Fatal(err)
	}
	if err := settleRename("build"); err == nil || !strings.Contains(err.Error(), "is now named web, but") {
		t.Fatalf("after the new record = %v", err)
	}
	if _, err := LoadRecord("build"); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("old record: %v", err)
	}
}

// Another computer may have taken over the name with --replace.
func TestLeftOverOfAnotherComputerIsKept(t *testing.T) {
	for id, own := range map[int64]bool{0: false, 7: false, 9: true} {
		if err := (&Record{RemoteID: id}).isRemote(&githubapi.Runner{ID: 9}); (err == nil) != own {
			t.Errorf("id %d: %v", id, err)
		}
	}
}
