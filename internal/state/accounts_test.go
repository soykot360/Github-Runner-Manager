package state

import (
	"bytes"
	"crypto/rand"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
)

func TestEncryptedAccountsSurviveReopen(t *testing.T) {
	path := filepath.Join(t.TempDir(), "state.db")
	key := randomKey(t)
	db, err := Open(path, key)
	if err != nil {
		t.Fatal(err)
	}
	want := Account{ID: "99d8c703-53c8-4b67-84e4-b514d2816adc", Login: "sensitive-account-metadata", GitHubID: 42}
	if err := db.AddAccount(want); err != nil {
		t.Fatal(err)
	}
	if err := db.Check(); err != nil {
		t.Fatal(err)
	}
	if err := db.AddAccount(Account{ID: want.ID, Login: "changed", GitHubID: 43}); err == nil {
		t.Fatal("account ID was mutable")
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}

	contents, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	if bytes.HasPrefix(contents, []byte("SQLite format 3")) || bytes.Contains(contents, []byte(want.Login)) {
		t.Fatal("database contains plaintext")
	}
	if other, err := Open(path, randomKey(t)); err == nil {
		other.Close()
		t.Fatal("wrong key opened the database")
	}
	if plain, err := exec.LookPath("sqlite3"); err == nil {
		if err := exec.Command(plain, "-readonly", path, "select * from accounts").Run(); err == nil {
			t.Fatal("plain SQLite opened the database")
		}
	}
	db, err = Open(path, key)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	accounts, err := db.Accounts()
	if err != nil || len(accounts) != 1 || accounts[0] != want {
		t.Fatalf("reopened accounts = %v, %v", accounts, err)
	}
	if err := db.RemoveAccount(want.ID); err != nil {
		t.Fatal(err)
	}
	accounts, err = db.Accounts()
	if err != nil || len(accounts) != 0 {
		t.Fatalf("removed account still listed: %v, %v", accounts, err)
	}
}

func randomKey(t *testing.T) []byte {
	t.Helper()
	key := make([]byte, 32)
	if _, err := rand.Read(key); err != nil {
		t.Fatal(err)
	}
	return key
}

func TestIntegrityCheckDetectsTamperedPage(t *testing.T) {
	path := filepath.Join(t.TempDir(), "state.db")
	key := randomKey(t)
	db, err := Open(path, key)
	if err != nil {
		t.Fatal(err)
	}
	if err := db.AddAccount(Account{ID: "f44a403e-86e9-4013-a521-bfc6436cf7e0", Login: "example", GitHubID: 67}); err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	encrypted, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	// Flip data in the last encrypted page, leaving the file header intact.
	encrypted[len(encrypted)-128] ^= 0x80
	if err := os.WriteFile(path, encrypted, 0600); err != nil {
		t.Fatal(err)
	}
	db, err = Open(path, key)
	if err != nil {
		return
	}
	defer db.Close()
	if err := db.Check(); err == nil {
		t.Fatal("integrity check accepted a tampered page")
	}
}

func TestAccountPreferencesPersistAndDefaultMoves(t *testing.T) {
	path := filepath.Join(t.TempDir(), "state.db")
	key := bytes.Repeat([]byte{42}, 32)
	db, err := Open(path, key)
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"one", "two"} {
		if err := db.AddAccount(Account{ID: id, Login: id, GitHubID: 50}); err != nil {
			t.Fatal(err)
		}
	}
	if err := db.RenameAccount("one", "On-call"); err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{"one", "two"} {
		if err := db.SetDefaultAccount(id); err != nil {
			t.Fatal(err)
		}
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	db, err = Open(path, key)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	items, err := db.Accounts()
	if err != nil || len(items) != 2 || items[0].DisplayName != "On-call" || items[0].Default || !items[1].Default {
		t.Fatalf("preferences: %+v, %v", items, err)
	}
}

func TestPreviewSchemaMigratesWithoutChangingProfileIdentity(t *testing.T) {
	path := filepath.Join(t.TempDir(), "previous.db")
	key := bytes.Repeat([]byte{12}, 32)
	db, err := Open(path, key)
	if err != nil {
		t.Fatal(err)
	}
	err = db.exec("DROP TABLE accounts; " + accountSchema + "INSERT INTO accounts(id, login, github_id) VALUES('saved-id','saved-login',12);")
	if err != nil {
		t.Fatal(err)
	}
	if err := db.Close(); err != nil {
		t.Fatal(err)
	}
	db, err = Open(path, key)
	if err != nil {
		t.Fatal(err)
	}
	defer db.Close()
	rows, err := db.Accounts()
	if err != nil || len(rows) != 1 || rows[0] != (Account{ID: "saved-id", Login: "saved-login", GitHubID: 12}) {
		t.Fatalf("earlier profile changed during migration: %#v, %v", rows, err)
	}
}
