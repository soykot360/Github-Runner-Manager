//go:build !windows

package runners

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

// fakeInstall writes a runner tree the way staging leaves it: owner-only
// modes, executable except for .dll files.
func fakeInstall(t *testing.T, dir string, files map[string]string) {
	t.Helper()
	for rel, body := range files {
		p := filepath.Join(dir, rel)
		if err := os.MkdirAll(filepath.Dir(p), 0o700); err != nil {
			t.Fatal(err)
		}
		mode := os.FileMode(0o700)
		if strings.HasSuffix(rel, ".dll") {
			mode = 0o600
		}
		if err := os.WriteFile(p, []byte(body), mode); err != nil {
			t.Fatal(err)
		}
	}
}

func sameInode(t *testing.T, a, b string) bool {
	t.Helper()
	ia, errA := os.Lstat(a)
	ib, errB := os.Lstat(b)
	return errA == nil && errB == nil && os.SameFile(ia, ib)
}

func TestShareRunnerFiles(t *testing.T) {
	setupBase(t)
	ctx := context.Background()
	files := map[string]string{
		"bin/Runner.Listener":       "listener",
		"bin/Runner.Listener.dll":   "dll",
		"externals/node24/bin/node": "node",
		"config.sh":                 "per-runner script",
	}
	a, b := filepath.Join(Base, "runners", "a"), filepath.Join(Base, "runners", "b")
	fakeInstall(t, a, files)
	fakeInstall(t, b, files)
	if err := os.WriteFile(filepath.Join(b, "bin", "Runner.Listener.dll"), []byte("DLL"), 0o600); err != nil {
		t.Fatal(err) // same size, other content
	}
	for _, dir := range []string{a, b} {
		if err := shareRunnerFiles(ctx, dir, "2.0.0"); err != nil {
			t.Fatal(err)
		}
	}
	store := filepath.Join(packagesDir(), "2.0.0")
	for _, c := range []struct {
		rel    string
		linked bool
		mode   os.FileMode
	}{
		{"bin/Runner.Listener", true, 0o555},
		{"externals/node24/bin/node", true, 0o555},
		{"bin/Runner.Listener.dll", false, 0o444}, // differs in b: b keeps its own copy
	} {
		if got := sameInode(t, filepath.Join(a, c.rel), filepath.Join(b, c.rel)); got != c.linked {
			t.Errorf("%s shared by both runners = %v, want %v", c.rel, got, c.linked)
		}
		if !sameInode(t, filepath.Join(a, c.rel), filepath.Join(store, c.rel)) {
			t.Errorf("%s of the first runner is not the shared copy", c.rel)
		}
		if info, err := os.Stat(filepath.Join(store, c.rel)); err != nil || info.Mode().Perm() != c.mode {
			t.Errorf("%s shared mode = %v, %v; want %v (nobody may write it)", c.rel, info.Mode().Perm(), err, c.mode)
		}
	}
	if _, err := os.Lstat(filepath.Join(store, "config.sh")); err == nil {
		t.Error("files outside bin and externals must stay per runner")
	}
	if err := shareRunnerFiles(ctx, a, "2.0.0"); err != nil {
		t.Fatalf("sharing again must be a no-op: %v", err)
	}

	// Removing one runner keeps what the other still links to.
	if err := os.RemoveAll(a); err != nil {
		t.Fatal(err)
	}
	if err := pruneSharedFiles(ctx); err != nil {
		t.Fatal(err)
	}
	if !sameInode(t, filepath.Join(b, "bin/Runner.Listener"), filepath.Join(store, "bin/Runner.Listener")) {
		t.Fatal("prune removed a file another runner uses")
	}
	if _, err := os.Lstat(filepath.Join(store, "bin/Runner.Listener.dll")); err == nil {
		t.Fatal("prune kept a shared file no runner uses")
	}
	if err := os.RemoveAll(b); err != nil {
		t.Fatal(err)
	}
	if err := pruneSharedFiles(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(store); err == nil {
		t.Fatal("prune left an unused version behind")
	}
}

func TestShareRunnerFilesEdges(t *testing.T) {
	setupBase(t)
	ctx := context.Background()
	for _, v := range []string{"", ".", "..", "../x", `a\b`} {
		if err := shareRunnerFiles(ctx, t.TempDir(), v); err == nil {
			t.Errorf("version %q accepted", v)
		}
	}
	if err := shareRunnerFiles(ctx, t.TempDir(), "2.0.0"); err != nil {
		t.Errorf("a tree without bin or externals: %v", err)
	}
	if err := pruneSharedFiles(ctx); err != nil {
		t.Errorf("prune without a shared store: %v", err)
	}
	dir := filepath.Join(Base, "runners", "c")
	fakeInstall(t, dir, map[string]string{"bin/run": "x"})
	if err := os.Symlink("run", filepath.Join(dir, "bin", "alias")); err != nil {
		t.Fatal(err)
	}
	if err := shareRunnerFiles(ctx, dir, "2.0.0"); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(filepath.Join(packagesDir(), "2.0.0", "bin", "alias")); err == nil {
		t.Error("a symbolic link must not enter the shared copy")
	}
}

// Install and Remove drive sharing and pruning when it is on.
func TestInstallSharesAndRemovePrunes(t *testing.T) {
	req := setupBase(t)
	old := sharePackages
	sharePackages = true
	t.Cleanup(func() { sharePackages = old })
	h := newFake()
	h.stageHook = func(dir string) { fakeInstall(t, dir, map[string]string{"bin/Runner.Listener": "listener"}) }
	if _, err := Install(context.Background(), h, req, token, os.Getuid(), nil); err != nil {
		t.Fatal(err)
	}
	listener := filepath.Join(InstallDir(req.Name), "bin", "Runner.Listener")
	if shared(listener) != 2 {
		t.Fatalf("installed runner file links = %d, want 2 (runner and shared copy)", shared(listener))
	}
	if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{Unregister: true, Token: token, DeleteUser: true, DeleteWorkspace: true}, os.Getuid(), nil); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(packagesDir()); err != nil {
		t.Fatalf("packages folder: %v", err)
	}
	if entries, _ := os.ReadDir(packagesDir()); len(entries) != 0 {
		t.Fatalf("removing the last runner must prune its shared files: %v", entries)
	}
}

// Updates share the new version and prune a version once no runner keeps it:
// the replaced version stays beside the current one for rollback.
func TestUpdateSharesAndPrunesVersions(t *testing.T) {
	req := setupBase(t)
	oldShare, oldRelease := sharePackages, releaseFor
	sharePackages = true
	releaseFor = func(_ context.Context, v string) (runnerpkg.Asset, error) { return runnerpkg.Asset{Version: v}, nil }
	t.Cleanup(func() { sharePackages, releaseFor = oldShare, oldRelease })
	h := newFake()
	body := "pinned"
	h.stageHook = func(dir string) {
		fakeInstall(t, dir, map[string]string{"bin/Runner.Listener": body, "externals/node/bin/node": "node"})
	}
	ctx := context.Background()
	if _, err := Install(ctx, h, req, token, 0, nil); err != nil {
		t.Fatal(err)
	}
	listener := filepath.Join(InstallDir(req.Name), "bin", "Runner.Listener")
	version := func(v string) string { return filepath.Join(packagesDir(), v, "bin", "Runner.Listener") }
	for _, v := range []string{"9.9.9", "9.9.10"} {
		body = v
		if _, err := UpdateRunner(ctx, h, req.Name, v, 0, false, nil); err != nil {
			t.Fatal(err)
		}
		if !sameInode(t, listener, version(v)) {
			t.Fatalf("after updating to %s the runner does not use the shared copy", v)
		}
	}
	if !sameInode(t, filepath.Join(InstallDir(req.Name), "bin.9.9.9", "Runner.Listener"), version("9.9.9")) {
		t.Fatal("the version kept for rollback lost its shared files")
	}
	if _, err := os.Lstat(filepath.Join(packagesDir(), runnerpkg.Version)); err == nil {
		t.Fatal("the version two updates back is still in the shared store")
	}
	if _, err := RollbackRunner(ctx, h, req.Name, 0, false, nil); err != nil || !sameInode(t, listener, version("9.9.9")) {
		t.Fatalf("rollback to the shared 9.9.9: %v", err)
	}
}

// The handover gives the runner its tree but leaves shared files to their owner.
func TestHandOverKeepsSharedFiles(t *testing.T) {
	setupBase(t)
	groups, _ := os.Getgroups()
	dir := filepath.Join(Base, "runners", "h")
	fakeInstall(t, dir, map[string]string{"bin/shared": "s", "bin/private": "p"})
	info, err := os.Stat(filepath.Join(dir, "bin", "private"))
	if err != nil {
		t.Fatal(err)
	}
	gid := -1
	for _, g := range groups {
		if g != int(info.Sys().(*syscall.Stat_t).Gid) {
			gid = g
		}
	}
	if gid < 0 {
		t.Skip("needs a second group to see the handover")
	}
	oldOwner := sharedOwner
	sharedOwner = os.Getuid()
	t.Cleanup(func() { sharedOwner = oldOwner })
	if err := shareFile(filepath.Join(dir, "bin", "shared"), filepath.Join(packagesDir(), "1", "bin", "shared")); err != nil {
		t.Fatal(err)
	}
	if err := handOverTree(dir, Account{UID: os.Getuid(), GID: gid}); err != nil {
		t.Fatal(err)
	}
	groupOf := func(name string) int {
		info, _ := os.Lstat(filepath.Join(dir, "bin", name))
		return int(info.Sys().(*syscall.Stat_t).Gid)
	}
	if groupOf("private") != gid || groupOf("shared") == gid {
		t.Fatalf("handover: private group %d, shared group %d; want %d and unchanged", groupOf("private"), groupOf("shared"), gid)
	}
}
