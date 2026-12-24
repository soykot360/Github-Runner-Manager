package appupdate

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestFailedPortableRelaunchKeepsBackupWhenRestoreFails(t *testing.T) {
	dir := t.TempDir()
	target := filepath.Join(dir, "ghrunner-desktop")
	stage := filepath.Join(dir, "staged")
	for path, content := range map[string]string{target: "previous", stage: "updated"} {
		if err := os.WriteFile(path, []byte(content), 0700); err != nil {
			t.Fatal(err)
		}
	}
	launchErr := errors.New("launch failed")
	err := activateLinuxDesktop(stage, target, func() error {
		if err := os.Remove(target); err != nil {
			t.Fatal(err)
		}
		// A directory at the destination prevents restoring a regular file.
		if err := os.Mkdir(target, 0700); err != nil {
			t.Fatal(err)
		}
		return launchErr
	})
	if !errors.Is(err, launchErr) {
		t.Fatalf("expected launch failure, got %v", err)
	}
	backups, err := filepath.Glob(filepath.Join(dir, ".ghrunner-previous-*"))
	if err != nil || len(backups) != 1 {
		t.Fatalf("expected one recoverable backup, got %v (%v)", backups, err)
	}
	if data, err := os.ReadFile(backups[0]); err != nil || string(data) != "previous" {
		t.Fatalf("expected the previous executable, got %q (%v)", data, err)
	}
}

func TestFailedPortableRelaunchRestoresTarget(t *testing.T) {
	dir := t.TempDir()
	target := filepath.Join(dir, "ghrunner-desktop")
	stage := filepath.Join(dir, "staged")
	for path, content := range map[string]string{target: "previous", stage: "updated"} {
		if err := os.WriteFile(path, []byte(content), 0700); err != nil {
			t.Fatal(err)
		}
	}
	err := activateLinuxDesktop(stage, target, func() error { return errors.New("launch failed") })
	if err == nil || !strings.Contains(err.Error(), "restored") {
		t.Fatalf("expected restored status, got %v", err)
	}
	if data, err := os.ReadFile(target); err != nil || string(data) != "previous" {
		t.Fatalf("expected the previous executable, got %q (%v)", data, err)
	}
}

func TestCompanionVersion(t *testing.T) {
	for status, want := range map[string]string{
		"installed 0.1.1~beta.5": "0.1.1-beta.5", "installed 0.1.1~beta.9": "0.1.1-beta.9",
		"installed 1.0.0": "", "installed 1.0.1": "", "config-files 0.1.1~beta.5": "", "": "",
	} {
		if version, needed := companionVersion(status, "1.0.0"); needed != (want != "") || needed && version != want {
			t.Errorf("%q: %q, %v", status, version, needed)
		}
	}
}
