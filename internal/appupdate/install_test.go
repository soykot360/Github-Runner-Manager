package appupdate

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestReplaceFiles(t *testing.T) {
	write := func(t *testing.T, path, data string) {
		t.Helper()
		if err := os.WriteFile(path, []byte(data), 0600); err != nil {
			t.Fatal(err)
		}
	}
	for _, fail := range []bool{false, true} {
		dir := t.TempDir()
		app, library, user := filepath.Join(dir, "app.exe"), filepath.Join(dir, "new.dll"), filepath.Join(dir, "user.txt")
		write(t, app, "old")
		write(t, user, "keep")
		err := replaceFiles(dir, []string{"app.exe", "new.dll"}, func() error {
			if _, err := os.Stat(app); !errors.Is(err, os.ErrNotExist) {
				t.Errorf("running file was not moved aside: %v", err)
			}
			write(t, app, "new")
			write(t, library, "new")
			if fail {
				return errors.New("installer failed")
			}
			return nil
		})
		if (err != nil) != fail {
			t.Fatalf("fail=%v: %v", fail, err)
		}
		want := map[string]string{app: "new", library: "new", user: "keep"}
		if fail {
			want = map[string]string{app: "old", user: "keep"}
			if _, err := os.Stat(library); !errors.Is(err, os.ErrNotExist) {
				t.Errorf("added file survived the rollback: %v", err)
			}
		}
		for path, data := range want {
			if got, err := os.ReadFile(path); err != nil || string(got) != data {
				t.Errorf("fail=%v %s = %q, %v", fail, filepath.Base(path), got, err)
			}
		}
	}
}

func TestReplaceFilesDiscardsStaleFiles(t *testing.T) {
	dir := t.TempDir()
	saved := filepath.Join(dir, previousDirectory)
	if err := os.Mkdir(saved, 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(saved, "app.exe"), []byte("stale"), 0600); err != nil {
		t.Fatal(err)
	}
	if err := replaceFiles(dir, []string{"app.exe"}, func() error { return nil }); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(saved, "app.exe")); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("stale file was kept: %v", err)
	}
}

func TestReviewedUpdate(t *testing.T) {
	verified := Result{
		Status: "available", Version: "1.2.3", Source: "reviewed-commit",
		Artifact: &Artifact{SHA256: "reviewed-digest"},
	}
	for _, tc := range []struct {
		name, version, source, digest string
		want                          bool
	}{
		{"exact", "1.2.3", "reviewed-commit", "reviewed-digest", true},
		{"new release", "1.2.4", "reviewed-commit", "reviewed-digest", false},
		{"changed commit", "1.2.3", "different-commit", "reviewed-digest", false},
		{"changed package", "1.2.3", "reviewed-commit", "different-digest", false},
		{"missing review", "", "", "", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := verified.MatchesReviewedUpdate(tc.version, tc.source, tc.digest); got != tc.want {
				t.Errorf("MatchesReviewedUpdate = %t, want %t", got, tc.want)
			}
		})
	}
}
