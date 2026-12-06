//go:build linux || darwin

package runners

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
)

var pass = []byte("correct horse battery staple")

func sealed(t *testing.T, b StateBackup) []byte {
	t.Helper()
	data, err := SealStateBackup(b, pass)
	if err != nil {
		t.Fatal(err)
	}
	return data
}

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
	if err != nil || len(b.Records) != 1 || len(b.Policy.Grants) != 1 || b.Format != stateBackupV2 {
		t.Fatalf("backup %+v %v", b, err)
	}
	file := sealed(t, b)
	if strings.Contains(string(file), req.Name) || strings.Contains(string(file), req.User) {
		t.Fatal("the backup file is not encrypted")
	}
	b, err = OpenStateBackup(file, pass)
	if err != nil {
		t.Fatal(err)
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
}

func TestStateBackupRefusesWrongPassphraseAndTampering(t *testing.T) {
	req := setupBase(t)
	if _, err := Install(context.Background(), newFake(), req, token, os.Getuid(), nil); err != nil {
		t.Fatal(err)
	}
	b, err := backupState()
	if err != nil {
		t.Fatal(err)
	}
	file := sealed(t, b)
	if _, err := OpenStateBackup(file, []byte("a different passphrase")); err == nil || !strings.Contains(err.Error(), "passphrase is wrong") {
		t.Fatalf("wrong passphrase: %v", err)
	}
	if _, err := OpenStateBackup(file, []byte("short")); err == nil {
		t.Fatal("a passphrase under 14 bytes was accepted")
	}
	for _, i := range []int{0, len(stateMagic) + 2, len(file) / 2, len(file) - 1} {
		bad := append([]byte(nil), file...)
		bad[i] ^= 1
		if _, err := OpenStateBackup(bad, pass); err == nil {
			t.Fatalf("a backup changed at byte %d was accepted", i)
		}
	}
	if _, err := OpenStateBackup(file[:len(file)-5], pass); err == nil {
		t.Fatal("a truncated backup was accepted")
	}
	if _, err := OpenStateBackup(append(make([]byte, MaxStateFile), file...), pass); err == nil {
		t.Fatal("an oversized file was accepted")
	}
}

func TestStateBackupRejectsInvalidEntries(t *testing.T) {
	req := setupBase(t)
	if _, err := Install(context.Background(), newFake(), req, token, os.Getuid(), nil); err != nil {
		t.Fatal(err)
	}
	good, err := backupState()
	if err != nil {
		t.Fatal(err)
	}
	clone := func() StateBackup {
		var b StateBackup
		data, _ := json.Marshal(good)
		_ = json.Unmarshal(data, &b)
		return b
	}
	cases := map[string]func(b *StateBackup){
		"null record":      func(b *StateBackup) { b.Records = append(b.Records, nil) },
		"duplicate runner": func(b *StateBackup) { b.Records = append(b.Records, b.Records[0]) },
		"invalid request":  func(b *StateBackup) { b.Records[0].Request.User = "root" },
		"negative owner":   func(b *StateBackup) { b.Records[0].Owner = -1 },
		"relative grant":   func(b *StateBackup) { b.Records[0].Grants = []AppliedGrant{{Path: "etc", Access: ReadOnly}} },
		"unknown access":   func(b *StateBackup) { b.Records[0].Grants = []AppliedGrant{{Path: "/srv", Access: "all"}} },
		"unknown role": func(b *StateBackup) {
			b.Policy.Grants = []AccessGrant{{Role: "root", Kind: "user", Name: "x", ID: "1"}}
		},
		"foreign priors":   func(b *StateBackup) { b.Priors = map[string]map[string]ACLSnapshot{"someone": {"/srv": {}}} },
		"foreign rights":   func(b *StateBackup) { b.Rights = map[string][]string{"someone": {"SeServiceLogonRight"}} },
		"unknown right":    func(b *StateBackup) { b.Rights = map[string][]string{req.User: {"SeDebugPrivilege"}} },
		"v2 with checksum": func(b *StateBackup) { b.Checksum = "x" },
		"unknown format":   func(b *StateBackup) { b.Format = "ghrunner-state/9" },
	}
	for name, change := range cases {
		b := clone()
		change(&b)
		if _, err := SealStateBackup(b, pass); err == nil && b.Format == stateBackupV2 {
			if _, err := OpenStateBackup(sealed(t, b), pass); err == nil {
				t.Errorf("%s: accepted when opened", name)
			}
		}
		_ = os.RemoveAll(stateDir())
		if rep, err := restoreState(b); err == nil || !strings.Contains(err.Error(), "nothing was restored") || len(rep.Restored) != 0 {
			t.Errorf("%s: helper accepted it: %+v %v", name, rep, err)
		}
		if recs, _ := List(); len(recs) != 0 {
			t.Errorf("%s: a journal was written", name)
		}
	}
	if _, err := OpenStateBackup([]byte(`{"format":"ghrunner-state/2","records":[]} {}`), nil); err == nil {
		t.Error("trailing data accepted")
	}
	if _, err := OpenStateBackup([]byte(`{"format":"ghrunner-state/1","records":[],"extra":1}`), nil); err == nil {
		t.Error("unknown field accepted")
	}
}

// Version 1 files are plain checksummed JSON without saved permissions. They
// are still read; a runner whose permissions are no longer on record is not
// restored, because its removal could not undo its grants.
func TestStateBackupMigratesVersion1(t *testing.T) {
	req := setupBase(t)
	dir := rootFolder(t)
	req.Folders = []FolderGrant{{Path: dir, Access: ReadOnly}}
	if _, err := Install(context.Background(), newFake(), req, token, os.Getuid(), nil); err != nil {
		t.Fatal(err)
	}
	_ = os.MkdirAll(InstallDir(req.Name), 0o755)
	records, _ := ListStrict()
	v1 := StateBackup{Format: stateBackupV1, Records: records}
	v1.Checksum = v1.sum()
	data, _ := json.MarshalIndent(v1, "", "  ")
	if !IsLegacyStateBackup(data) {
		t.Fatal("a version 1 file is not recognized")
	}
	b, err := OpenStateBackup(data, nil)
	if err != nil {
		t.Fatal(err)
	}

	// Journals lost, saved permissions still here: the runner comes back.
	_ = os.Remove(filepath.Join(journalDir(), req.Name+".json"))
	if rep, err := restoreState(b); err != nil || len(rep.Restored) != 1 || rep.Format != stateBackupV1 {
		t.Fatalf("v1 restore with permissions on record: %+v %v", rep, err)
	}
	// Everything lost: refused for that runner, with the reason.
	_ = os.RemoveAll(stateDir())
	if rep, err := restoreState(b); err != nil || len(rep.Restored) != 0 || !strings.Contains(rep.Skipped[req.Name], "version 1") {
		t.Fatalf("v1 restore without permissions on record: %+v %v", rep, err)
	}
	edited := strings.Replace(string(data), `"user_created": true`, `"user_created": false`, 1)
	if _, err := OpenStateBackup([]byte(edited), nil); err == nil || !strings.Contains(err.Error(), "changed or damaged") {
		t.Fatalf("an edited v1 backup is refused: %v", err)
	}
}

// A restore stopped between runners is completed by running it again.
func TestStateBackupInterruptedRestore(t *testing.T) {
	first := setupBase(t)
	dir := rootFolder(t)
	h := newFake()
	second := first
	second.Name, second.User = "build-02", "ghr-build-02"
	second.Folders = []FolderGrant{{Path: dir, Access: ReadOnly}}
	for _, r := range []Request{first, second} {
		if _, err := Install(context.Background(), h, r, token, os.Getuid(), nil); err != nil {
			t.Fatal(err)
		}
		_ = os.MkdirAll(InstallDir(r.Name), 0o755)
	}
	b, err := backupState()
	if err != nil || len(b.Priors[second.User]) == 0 {
		t.Fatalf("saved permissions missing from the backup: %+v %v", b.Priors, err)
	}
	_ = os.RemoveAll(stateDir())
	if err := os.MkdirAll(priorsPath(second.User), 0o700); err != nil { // reading it fails: the restore stops at build-02
		t.Fatal(err)
	}
	if rep, err := restoreState(b); err == nil || len(rep.Restored) != 1 {
		t.Fatalf("interrupted restore: %+v %v", rep, err)
	}
	_ = os.RemoveAll(priorsPath(second.User))
	rep, err := restoreState(b)
	if err != nil || len(rep.Restored) != 1 || rep.Restored[0] != second.Name || !strings.Contains(rep.Skipped[first.Name], "already managed") {
		t.Fatalf("second run: %+v %v", rep, err)
	}
	if recs, _ := ListStrict(); len(recs) != 2 {
		t.Fatalf("after the second run: %d journals", len(recs))
	}
}

// After a restore, removal puts back exactly the permissions recorded at the
// first grant, from the backup.
func TestStateBackupRestoreThenExactCleanup(t *testing.T) {
	req := setupBase(t)
	dir := rootFolder(t)
	req.Folders = []FolderGrant{{Path: dir, Access: ReadWrite}}
	h := newFake()
	h.snapshot = func(p string) ACLSnapshot {
		return ACLSnapshot{Recursive: p == dir, Files: []ACLRecord{{Path: p, Access: "r-x", Mask: "rwx"}}}
	}
	if _, err := Install(context.Background(), h, req, token, os.Getuid(), nil); err != nil {
		t.Fatal(err)
	}
	_ = os.MkdirAll(InstallDir(req.Name), 0o755)
	want, _ := loadPriors(req.User)
	if err := noteAddedRight(req.User, "SeServiceLogonRight"); err != nil {
		t.Fatal(err)
	}
	b, err := backupState()
	if err != nil {
		t.Fatal(err)
	}
	if b, err = OpenStateBackup(sealed(t, b), pass); err != nil {
		t.Fatal(err)
	}
	_ = os.RemoveAll(stateDir())
	if rep, err := restoreState(b); err != nil || len(rep.Restored) != 1 {
		t.Fatalf("restore: %+v %v", rep, err)
	}
	if got, _ := loadAddedRights(req.User); len(got) != 1 {
		t.Fatalf("recorded rights not restored: %v", got)
	}
	if _, err := Remove(context.Background(), h, req.Name, RemoveOptions{DeleteWorkspace: true}, 0, nil); err != nil {
		t.Fatal(err)
	}
	if len(h.grants) != 0 || !reflect.DeepEqual(h.restored, want) {
		t.Fatalf("cleanup after restore: grants=%v restored=%v want=%v", h.grants, h.restored, want)
	}
	if _, err := os.Stat(priorsPath(req.User)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("saved permissions kept after cleanup: %v", err)
	}
	if len(h.released) != 1 {
		t.Fatalf("the restored rights record was not released: %v", h.released)
	}
}

// The largest backup a computer can make travels to the helper and back.
func TestStateBackupFitsHelperTransport(t *testing.T) {
	big := StateBackup{Format: stateBackupV2, Records: []*Record{}, Priors: map[string]map[string]ACLSnapshot{}}
	pad := strings.Repeat("a", 200)
	var files []ACLRecord
	for size := 0; size < MaxStateBackup-4096; size += 240 {
		files = append(files, ACLRecord{Path: "/srv/" + pad, Access: `r"x`})
	}
	big.Priors["u"] = map[string]ACLSnapshot{"/srv": {Files: files}}
	plain, _ := json.Marshal(big)
	if len(plain) > MaxStateBackup || len(plain) < MaxStateBackup*9/10 {
		t.Fatalf("test backup is %d bytes, want just under %d", len(plain), MaxStateBackup)
	}
	line, _ := json.Marshal(HelperRequest{Version: helperProtocol, Op: "restore", Backup: &big})
	client, server := net.Pipe()
	go func() { _, _ = client.Write(append(line, '\n')); _ = client.Close() }()
	if _, _, err := readRequest(server); err != nil {
		t.Fatalf("a maximal restore request was refused: %v", err)
	}
	reply, _ := json.Marshal(message{Result: &HelperResult{Text: string(plain)}})
	conn := struct {
		io.Reader
		io.Writer
	}{bytes.NewReader(append(reply, '\n')), io.Discard}
	if res, err := exchange(conn, HelperRequest{}, nil); err != nil || len(res.Text) != len(plain) {
		t.Fatalf("a maximal backup reply was refused: %v", err)
	}
}
