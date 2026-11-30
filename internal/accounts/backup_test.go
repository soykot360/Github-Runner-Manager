package accounts

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/state"
)

func TestPortableProfileRecovery(t *testing.T) {
	root := t.TempDir()
	sourceSecrets := make(memoryVault)
	source, err := open(t.Context(), filepath.Join(root, "source"), sourceSecrets)
	if err != nil {
		t.Fatal(err)
	}
	defer source.Close()
	profile := state.Account{ID: "7f4ef337-c8fc-41de-8629-b7cb1f166ba4", Login: "private-profile-name", GitHubID: 30}
	if err := source.db.AddAccount(profile); err != nil {
		t.Fatal(err)
	}
	sourceSecrets[profile.ID] = "fixture-credential-only-in-vault"
	backup := filepath.Join(root, "account.grmbackup")
	password := []byte("fixture passphrase used only for tests")
	if err := source.Backup(t.Context(), backup, password); err != nil {
		t.Fatal(err)
	}
	if err := source.Backup(t.Context(), backup, password); !errors.Is(err, os.ErrExist) {
		t.Fatalf("expected existing backup to survive: %v", err)
	}
	data, err := os.ReadFile(backup)
	if err != nil || bytes.Contains(data, []byte(profile.Login)) {
		t.Fatalf("account metadata was exposed: %v", err)
	}

	destinationSecrets := make(memoryVault)
	destination, err := open(t.Context(), filepath.Join(root, "destination"), destinationSecrets)
	if err != nil {
		t.Fatal(err)
	}
	defer destination.Close()
	data[len(data)-1] ^= 1
	tampered := filepath.Join(root, "tampered.grmbackup")
	if err := os.WriteFile(tampered, data, 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := destination.Restore(t.Context(), tampered, password); err == nil {
		t.Fatal("accepted modified backup")
	}
	if _, err := destination.Restore(t.Context(), backup, []byte("wrong fixture passphrase")); err == nil {
		t.Fatal("accepted wrong passphrase")
	}
	destinationSecrets[profile.ID] = "orphaned-fixture-credential"
	if _, err := destination.Restore(t.Context(), backup, password); err == nil {
		t.Fatal("attached a pre-existing unverified vault credential")
	}
	delete(destinationSecrets, profile.ID)
	if got, err := destination.Restore(t.Context(), backup, password); err != nil || got != 1 {
		t.Fatalf("expected one restored profile, got %d: %v", got, err)
	}
	if got, err := destination.Restore(t.Context(), backup, password); err != nil || got != 0 {
		t.Fatalf("restore was not idempotent, got %d: %v", got, err)
	}
	items, err := destination.List()
	if err != nil || len(items) != 1 || items[0] != profile {
		t.Fatalf("restored profiles differ: %v, %v", items, err)
	}
	if _, err := destination.Token(profile.ID); !errors.Is(err, ErrSecretMissing) {
		t.Fatalf("restore unexpectedly created a credential: %v", err)
	}
}
