//go:build linux || darwin

package runners

import (
	"archive/tar"
	"compress/gzip"
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/toolchain"
)

func fakeToolchains(t *testing.T, newestPatch *string) {
	realResolve, realFetch := resolveTool, fetchTool
	t.Cleanup(func() { resolveTool, fetchTool = realResolve, realFetch })
	resolveTool = func(_ context.Context, c toolchain.Catalog, spec string) (toolchain.Artifact, error) {
		v := "1.1.0"
		if spec != "1.1.0" {
			v = "1." + *newestPatch + ".0"
		}
		return toolchain.Artifact{Tool: c.Name(), Version: v, Arch: "x64", URL: "https://go.dev/dl/x", SHA256: strings.Repeat("a", 64), Format: "tar.gz", Strip: 1}, nil
	}
	fetchTool = func(_ context.Context, a toolchain.Artifact, dir string) (string, error) {
		path := filepath.Join(dir, "a.tar.gz")
		f, _ := os.Create(path)
		gz := gzip.NewWriter(f)
		tw := tar.NewWriter(gz)
		body := "#!/bin/sh\necho go" + a.Version
		_ = tw.WriteHeader(&tar.Header{Name: "go/bin/go", Mode: 0o755, Size: int64(len(body)), Typeflag: tar.TypeReg})
		_, _ = tw.Write([]byte(body))
		_ = tw.Close()
		_ = gz.Close()
		return path, f.Close()
	}
}

func TestToolchainLifecycle(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	me := os.Getuid()
	if _, err := Install(context.Background(), h, req, token, me, nil); err != nil {
		t.Fatal(err)
	}
	patch := "1"
	fakeToolchains(t, &patch)
	ctx := context.Background()
	one := []string{req.Name}

	if _, err := Toolchain(ctx, h, ToolRequest{Action: "install", Tool: "go", Spec: "1.1.0"}, me, nil); err == nil || !strings.Contains(err.Error(), "every runner") {
		t.Fatalf("every runner needs an administrator: %v", err)
	}
	if _, err := Toolchain(ctx, h, ToolRequest{Action: "install", Tool: "go", Spec: "1.1.0", Runners: one}, me+1, nil); err == nil || !strings.Contains(err.Error(), "another user") {
		t.Fatalf("someone else's runner: %v", err)
	}
	st, err := Toolchain(ctx, h, ToolRequest{Action: "install", Tool: "go", Spec: "1.1.0", Runners: one}, me, nil)
	if err != nil {
		t.Fatal(err)
	}
	store := filepath.Join(toolStore(), "go", "1.1.0", "x64")
	if _, err := os.Stat(filepath.Join(store, "bin", "go")); err != nil || len(st.Attached) != 1 || st.Attached[0].Mode != "link" {
		t.Fatalf("stored and linked: %v %+v", err, st.Attached)
	}
	if !strings.Contains(strings.Join(h.ran, "\n"), filepath.Join(toolCache(mustRecord(t, req.Name)), "go", "1.1.0", "x64")) {
		t.Fatalf("the runner's tool cache is changed as the runner user: %v", h.ran)
	}

	if _, err := Toolchain(ctx, h, ToolRequest{Action: "pin", Tool: "go", Spec: "1", Runners: one}, me, nil); err != nil {
		t.Fatal(err)
	}
	patch = "2"
	st, err = Toolchain(ctx, h, ToolRequest{Action: "update", Tool: "go", Runners: one}, me, nil)
	if err != nil || len(st.Attached) != 2 {
		t.Fatalf("update installs beside the old version: %v %+v", err, st.Attached)
	}
	last := st.History[len(st.History)-1]
	if last.Action != "update" || last.From != "1.1.0" || last.To != "1.2.0" {
		t.Fatalf("history: %+v", last)
	}
	st, err = Toolchain(ctx, h, ToolRequest{Action: "rollback", Tool: "go", Runners: one}, me, nil)
	if err != nil || len(st.Attached) != 1 || st.Attached[0].Version != "1.1.0" {
		t.Fatalf("rollback removes the update: %v %+v", err, st.Attached)
	}
	if _, err := Toolchain(ctx, h, ToolRequest{Action: "rollback", Tool: "go", Runners: one}, me, nil); err == nil {
		t.Fatal("nothing left to roll back")
	}

	if _, err := Toolchain(ctx, h, ToolRequest{Action: "remove", Tool: "go", Spec: "1.1.0", Purge: true}, 0, nil); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(store); !os.IsNotExist(err) {
		t.Fatal("purge deletes an unused shared copy")
	}
	if _, err := os.Stat(filepath.Join(toolStore(), "go", "1.2.0", "x64")); err != nil {
		t.Fatal("other versions stay")
	}
}

func mustRecord(t *testing.T, name string) *Record {
	rec, err := LoadRecord(name)
	if err != nil {
		t.Fatal(err)
	}
	return rec
}

type execHost struct{ *fakeHost }

func (execHost) RunAs(ctx context.Context, _ Account, dir string, _ []string, name string, args ...string) (string, error) {
	cmd := exec.CommandContext(ctx, name, args...)
	cmd.Dir = dir
	out, err := cmd.CombinedOutput()
	return string(out), err
}

func TestAttachScripts(t *testing.T) {
	store := filepath.Join(t.TempDir(), "store", "x64")
	_ = os.MkdirAll(filepath.Join(store, "bin"), 0o755)
	_ = os.WriteFile(filepath.Join(store, "bin", "tool"), []byte("x"), 0o755)
	dst := filepath.Join(t.TempDir(), "_tool", "go", "1.1.0", "x64")
	h := execHost{newFake()}
	for _, mode := range []string{"link", "copy"} {
		if out, err := runAsScript(context.Background(), h, Account{}, mode, dst, store); err != nil {
			t.Fatalf("%s: %s %v", mode, out, err)
		}
		info, err := os.Lstat(dst)
		if err != nil || (mode == "link") != (info.Mode()&os.ModeSymlink != 0) {
			t.Fatalf("%s: %v %v", mode, info, err)
		}
		if _, err := os.Stat(filepath.Join(dst, "bin", "tool")); err != nil {
			t.Fatalf("%s: tool not reachable: %v", mode, err)
		}
		if _, err := os.Stat(dst + ".complete"); err != nil {
			t.Fatalf("%s: setup-* actions need the .complete marker", mode)
		}
	}
	if out, err := runAsScript(context.Background(), h, Account{}, "remove", dst, ""); err != nil {
		t.Fatal(out, err)
	}
	if _, err := os.Lstat(dst); !os.IsNotExist(err) {
		t.Fatal("removed")
	}
	if _, err := os.Stat(filepath.Join(store, "bin", "tool")); err != nil {
		t.Fatal("removing a link must never touch the shared copy")
	}
}
