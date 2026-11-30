package runnerpkg

import (
	"archive/tar"
	"archive/zip"
	"compress/gzip"
	"context"
	"os"
	"path/filepath"
	"testing"
)

func TestTarExtractionRejectsUnsafeEntries(t *testing.T) {
	for _, entry := range []*tar.Header{
		{Name: "../escape", Mode: 0600, Typeflag: tar.TypeReg},
		{Name: "/escape", Mode: 0600, Typeflag: tar.TypeReg},
		{Name: "a/../escape", Mode: 0600, Typeflag: tar.TypeReg},
		{Name: "file:stream", Mode: 0600, Typeflag: tar.TypeReg},
		{Name: "link", Typeflag: tar.TypeLink, Linkname: "regular"},
		{Name: "link", Typeflag: tar.TypeSymlink, Linkname: "../../escape"},
		{Name: "externals/node24/bin/npm", Typeflag: tar.TypeSymlink, Linkname: "../../escape"},
	} {
		t.Run(entry.Name, func(t *testing.T) {
			parent := t.TempDir()
			archive := makeTar(t, parent, entry)
			target := filepath.Join(parent, "bundle")
			if err := extractArchive(context.Background(), archive, target, "darwin"); err == nil {
				t.Fatalf("extracted unsafe entry %+v", entry)
			}
			if _, err := os.Stat(target); !os.IsNotExist(err) {
				t.Fatalf("failed extract left staging data: %v", err)
			}
		})
	}
}

func TestTarExtractionLeavesOptionalAliasOut(t *testing.T) {
	parent := t.TempDir()
	archive := makeTar(t, parent,
		&tar.Header{Name: "bin/Runner.Listener", Mode: 0755},
		&tar.Header{Name: "config.sh", Mode: 0755},
		&tar.Header{Name: "run.sh", Mode: 0755},
		&tar.Header{Name: "externals/node24/bin/npm", Typeflag: tar.TypeSymlink, Linkname: "../lib/node_modules/npm/bin/npm-cli.js"},
	)
	target := filepath.Join(parent, "bundle")
	if err := extractArchive(context.Background(), archive, target, "darwin"); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(target, "bin", "Runner.Listener")); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(filepath.Join(target, "externals", "node24", "bin", "npm")); !os.IsNotExist(err) {
		t.Fatalf("archive produced a symbolic link: %v", err)
	}
}

func TestZipExtractionKeepsOriginalBinaryBytes(t *testing.T) {
	parent := t.TempDir()
	archive := filepath.Join(parent, "runner.zip")
	file, err := os.Create(archive)
	if err != nil {
		t.Fatal(err)
	}
	writer := zip.NewWriter(file)
	for _, name := range []string{"bin/Runner.Listener.exe", "config.cmd", "run.cmd"} {
		entry, err := writer.Create(name)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := entry.Write([]byte("fixture")); err != nil {
			t.Fatal(err)
		}
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	target := filepath.Join(parent, "bundle")
	if err := extractArchive(context.Background(), archive, target, "windows"); err != nil {
		t.Fatal(err)
	}
	got, err := os.ReadFile(filepath.Join(target, "bin", "Runner.Listener.exe"))
	if err != nil || string(got) != "fixture" {
		t.Fatalf("runner binary changed: %q, %v", got, err)
	}
}

func makeTar(t *testing.T, dir string, entries ...*tar.Header) string {
	t.Helper()
	name := filepath.Join(dir, "runner.tar.gz")
	file, err := os.Create(name)
	if err != nil {
		t.Fatal(err)
	}
	gz := gzip.NewWriter(file)
	writer := tar.NewWriter(gz)
	for _, entry := range entries {
		if err := writer.WriteHeader(entry); err != nil {
			t.Fatal(err)
		}
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	if err := gz.Close(); err != nil {
		t.Fatal(err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	return name
}
