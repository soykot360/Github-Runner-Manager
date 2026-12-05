//go:build linux || darwin

package runners

import (
	"context"
	"os"
	"strings"
	"testing"
)

func TestStateBackupRestore(t *testing.T) {
	req := setupBase(t)
	h := newFake()
	rec, err := Install(context.Background(), h, req, token, os.Getuid(), nil)
	if err != nil {
		t.Fatal(err)
	}
	_ = os.MkdirAll(InstallDir(req.Name), 0o755)
	_ = savePolicy(accessPolicy{Grants: []AccessGrant{{Role: RoleAuditor, Kind: "user", Name: "x", ID: "4242"}}})
	b, err := backupState()
	if err != nil || len(b.Records) != 1 || len(b.Policy.Grants) != 1 {
		t.Fatalf("backup %+v %v", b, err)
	}

	rep, err := restoreState(b)
	if err != nil || len(rep.Restored) != 0 || !strings.Contains(rep.Skipped[req.Name], "already managed") || rep.Policy != "kept" {
		t.Fatalf("a restore never replaces live state: %+v %v", rep, err)
	}

	// The state folder is lost but the runner is still installed.
	_ = os.RemoveAll(stateDir())
	rep, err = restoreState(b)
	if err != nil || len(rep.Restored) != 1 || !strings.HasPrefix(rep.Policy, "restored") {
		t.Fatalf("lost journals come back: %+v %v", rep, err)
	}
	if got, err := LoadRecord(req.Name); err != nil || got.Request.Target != rec.Request.Target || len(got.Steps) != len(rec.Steps) {
		t.Fatalf("restored journal differs: %v", err)
	}

	_ = os.RemoveAll(stateDir())
	_ = os.RemoveAll(InstallDir(req.Name))
	if rep, err := restoreState(b); len(rep.Restored) != 0 || !strings.Contains(rep.Skipped[req.Name], "not installed") {
		t.Fatalf("a runner not installed here is not restored: %+v %v", rep, err)
	}

	b.Records[0].UserCreated = !b.Records[0].UserCreated
	if _, err := restoreState(b); err == nil || !strings.Contains(err.Error(), "changed or damaged") {
		t.Fatalf("an edited backup is refused: %v", err)
	}
}
