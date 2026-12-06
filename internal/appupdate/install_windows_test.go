package appupdate

import (
	"archive/zip"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"golang.org/x/sys/windows"
)

func TestExtractWindowsBinariesIgnoresOtherPaths(t *testing.T) {
	dir := t.TempDir()
	archive := filepath.Join(dir, "update.zip")
	file, err := os.Create(archive)
	if err != nil {
		t.Fatal(err)
	}
	out := zip.NewWriter(file)
	for _, name := range []string{"GitHub Runner Manager/ghrunner.exe", "libcrypto-3-x64.dll", "../evil.exe", `..\evil.dll`, "licenses/x.exe", "C:evil.exe", "LICENSE"} {
		if _, err := out.Create(name); err != nil {
			t.Fatal(err)
		}
	}
	if err := out.Close(); err != nil {
		t.Fatal(err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	stage := filepath.Join(dir, "stage")
	if err := os.Mkdir(stage, 0700); err != nil {
		t.Fatal(err)
	}
	names, err := extractWindowsBinaries(archive, stage)
	if err != nil || !slices.Equal(names, []string{"ghrunner.exe", "libcrypto-3-x64.dll"}) {
		t.Fatalf("extracted %v, %v", names, err)
	}
}

func TestReplaceFilesMovesRunningExecutable(t *testing.T) {
	// The loaded test binary stands in for a running application.
	source, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	name := filepath.Base(source)
	moved := false
	err = replaceFiles(filepath.Dir(source), []string{name}, func() error {
		_, err := os.Stat(source)
		moved = errors.Is(err, os.ErrNotExist)
		return os.ErrInvalid
	})
	if !moved || !errors.Is(err, os.ErrInvalid) {
		t.Fatalf("running executable moved=%v, %v", moved, err)
	}
	if _, err := os.Stat(source); err != nil {
		t.Fatalf("running executable was not restored: %v", err)
	}
}

func TestMoveAsideWaitsForAFileHeldOpen(t *testing.T) {
	dir := t.TempDir()
	from, to := filepath.Join(dir, "app.exe"), filepath.Join(dir, "old.exe")
	if err := os.WriteFile(from, []byte("x"), 0o600); err != nil {
		t.Fatal(err)
	}
	// Opened without FILE_SHARE_DELETE, as a scanner does: a rename fails until it is closed.
	path, _ := windows.UTF16PtrFromString(from)
	h, err := windows.CreateFile(path, windows.GENERIC_READ, windows.FILE_SHARE_READ, nil, windows.OPEN_EXISTING, 0, 0)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(from, to); !heldOpen(err) {
		_ = windows.CloseHandle(h)
		t.Fatalf("expected a sharing violation, got %v", err)
	}
	go func() { time.Sleep(300 * time.Millisecond); _ = windows.CloseHandle(h) }()
	if err := moveAside(from, to); err != nil {
		t.Fatalf("moveAside did not wait for the handle: %v", err)
	}
}
