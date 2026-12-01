package appupdate

import (
	"archive/zip"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"testing"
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
