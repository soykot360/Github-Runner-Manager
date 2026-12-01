package appupdate

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
)

func TestFailedRelaunchRestoresInstalledBundle(t *testing.T) {
	root := t.TempDir()
	target, stage := filepath.Join(root, "installed.app"), filepath.Join(root, "staged.app")
	for path, marker := range map[string]string{target: "original", stage: "replacement"} {
		if err := os.Mkdir(path, 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(path, "marker"), []byte(marker), 0600); err != nil {
			t.Fatal(err)
		}
	}
	err := activateBundle(stage, target, func() error { return errors.New("launch failed") })
	if err == nil {
		t.Fatal("expected an installer failure")
	}
	marker, err := os.ReadFile(filepath.Join(target, "marker"))
	if err != nil || string(marker) != "original" {
		t.Fatalf("installed app was not restored: %q, %v", marker, err)
	}
}
