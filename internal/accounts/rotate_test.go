package accounts

import (
	"context"
	"path/filepath"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

func TestRotateKeySurvivesInterruption(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "state")
	secrets := make(memoryVault)
	reopen := func() *Profiles {
		t.Helper()
		p, err := open(context.Background(), dir, secrets)
		if err != nil {
			t.Fatal(err)
		}
		p.verify = func(context.Context, string, string) (githubapi.User, error) {
			return githubapi.User{ID: 7, Login: "alice"}, nil
		}
		return p
	}
	count := func(p *Profiles) int {
		list, err := p.List()
		if err != nil {
			t.Fatal(err)
		}
		return len(list)
	}
	p := reopen()
	if _, err := p.Add(context.Background(), "token-a"); err != nil {
		t.Fatal(err)
	}
	old := secrets[keyName]
	if err := p.RotateKey(); err != nil {
		t.Fatal(err)
	}
	if secrets[keyName] == old || secrets[pendingKeyName] != "" || count(p) != 1 {
		t.Fatal("rotation must replace the key and keep the data")
	}
	_ = p.Close()

	// Interrupted after re-keying, before the vault was updated.
	current := secrets[keyName]
	secrets[keyName], secrets[pendingKeyName] = old, current
	p = reopen()
	if count(p) != 1 || secrets[keyName] != current {
		t.Fatal("an interrupted rotation must finish with the new key")
	}
	if _, ok := secrets[pendingKeyName]; ok {
		t.Fatal("the pending key must be cleared")
	}
	_ = p.Close()

	// Interrupted before re-keying.
	secrets[pendingKeyName] = old
	p = reopen()
	if count(p) != 1 || secrets[keyName] != current {
		t.Fatal("an unused pending key must not replace the working one")
	}
	if _, ok := secrets[pendingKeyName]; ok {
		t.Fatal("the unused pending key must be cleared")
	}
	_ = p.Close()
}
