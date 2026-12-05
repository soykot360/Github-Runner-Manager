//go:build windows

package runners

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestDACLParts(t *testing.T) {
	flags, aces := daclParts("O:BAG:SYD:PAI(A;OICI;FA;;;SY)(A;OICIID;0x1200a9;;;S-1-5-21-1-2-3-1001)S:AI(AU;SA;FA;;;WD)")
	if flags != "PAI" || len(aces) != 2 {
		t.Fatalf("flags %q aces %q", flags, aces)
	}
	if !inherited(aces[1]) || inherited(aces[0]) {
		t.Fatal("inherited flag misread")
	}
	mine, others := aclFor(aces, "s-1-5-21-1-2-3-1001")
	if len(mine) != 1 || len(others) != 1 {
		t.Fatalf("mine %q others %q", mine, others)
	}
	if _, aces := daclParts("D:P"); aces != nil {
		t.Fatal("an empty DACL has no entries")
	}
}

func TestWindowsPathRules(t *testing.T) {
	for _, bad := range []string{`relative\dir`, `\\server\share\x`, `\\?\C:\x`, `C:\data:stream`, `C:\a\..\b`, `C:\100%`, `C:\`,
		filepath.Join(os.Getenv("SystemRoot"), "Temp"), Base, filepath.Join(Base, "work")} {
		if checkPathSyntax(bad) == nil {
			t.Errorf("%s accepted", bad)
		}
	}
	for _, good := range []string{`C:\work\builds`, `D:\cache`} {
		if err := checkPathSyntax(good); err != nil {
			t.Errorf("%s refused: %v", good, err)
		}
	}
	if !within(`c:\WORK\builds\x`, `C:\work\builds`) || within(`C:\work\builds2`, `C:\work\builds`) {
		t.Fatal("within must ignore case and respect folder boundaries")
	}
}

// TestWindowsHostAccount changes the machine: it creates and deletes a local
// account. It runs on disposable CI machines only (GHRM_WINDOWS_HOST_TEST=1).
func TestWindowsHostAccount(t *testing.T) {
	if os.Getenv("GHRM_WINDOWS_HOST_TEST") != "1" || !privileged() {
		t.Skip("set GHRM_WINDOWS_HOST_TEST=1 and run elevated on a disposable machine")
	}
	h := windowsHost{}
	b := make([]byte, 4)
	_, _ = rand.Read(b)
	name := "ghrmt" + hex.EncodeToString(b)
	a, err := h.CreateUser(name, "")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if err := h.DeleteUser(a); err != nil {
			t.Error(err)
		}
		if _, ok, _ := h.LookupUser(name); ok {
			t.Error("the account survived DeleteUser")
		}
	})
	if a.Admin || a.SID == "" || a.UID <= 0 {
		t.Fatalf("unexpected account %+v", a)
	}
	if p := h.UserProblems(context.Background(), a); len(p) != 0 {
		t.Fatalf("a created account must pass the restricted checks: %v", p)
	}

	old := Base
	Base = filepath.Join(t.TempDir(), "ghrm")
	t.Cleanup(func() { Base = old })
	if err := ensureStateDir(); err != nil {
		t.Fatal(err)
	}
	if h.CanAccess(context.Background(), a, Base, "write") {
		t.Fatal("runner accounts must not write the manager's folder")
	}

	shared := filepath.Join(t.TempDir(), "shared")
	if err := os.Mkdir(shared, 0o755); err != nil {
		t.Fatal(err)
	}
	snap, err := h.SnapshotACL(shared, a, true)
	if err != nil {
		t.Fatal(err)
	}
	if h.CanAccess(context.Background(), a, shared, "write") {
		t.Skip("the temp folder is already writable by every user; grant checks need a private folder")
	}
	if err := h.Grant(shared, a, "write", snap); err != nil {
		t.Fatal(err)
	}
	if !h.CanAccess(context.Background(), a, shared, "write") {
		t.Fatal("write grant not effective")
	}
	if err := h.RestoreACL(shared, a, snap); err != nil {
		t.Fatal(err)
	}
	if h.CanAccess(context.Background(), a, shared, "write") {
		t.Fatal("restore left write access behind")
	}

	work := filepath.Join(Base, "work")
	if err := os.Mkdir(work, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := giveTo(work, a); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(work, "who.cmd"), []byte("@echo user=%USERNAME% token=%GHRM_T%\r\n@whoami\r\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
	defer cancel()
	out, err := h.RunAs(ctx, a, work, []string{"GHRM_T=passed"}, "who.cmd", "arg one")
	if err != nil {
		t.Fatalf("%v: %s", err, out)
	}
	if !strings.Contains(strings.ToLower(out), strings.ToLower(`\`+name)) || !strings.Contains(out, "token=passed") {
		t.Fatalf("RunAs did not run as %s with the given environment: %q", name, out)
	}
	if _, err := h.RunAs(ctx, a, work, nil, "who.cmd", "a&b%PATH%"); err == nil {
		t.Fatal("an argument cmd.exe would expand must be refused")
	}
	if busy, err := h.Busy(&Record{Request: Request{Name: "none"}}, a); err != nil || busy {
		t.Fatalf("busy %v %v", busy, err)
	}
}
