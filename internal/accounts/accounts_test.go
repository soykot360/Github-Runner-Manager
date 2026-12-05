package accounts

import (
	"context"
	"crypto/rand"
	"errors"
	"os"
	"path/filepath"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

type memoryVault map[string]string

func (m memoryVault) Get(id string) (string, error) {
	value, ok := m[id]
	if !ok {
		return "", ErrSecretMissing
	}
	return value, nil
}

func (m memoryVault) Set(id, value string) error {
	m[id] = value
	return nil
}

func (m memoryVault) Delete(id string) error {
	if _, ok := m[id]; !ok {
		return ErrSecretMissing
	}
	delete(m, id)
	return nil
}

func TestProfilesRemainIsolatedAcrossSessions(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "state")
	secrets := make(memoryVault)
	profiles, err := open(context.Background(), dir, secrets)
	if err != nil {
		t.Fatal(err)
	}
	verify := func(_ context.Context, _ string, token string) (githubapi.User, error) {
		switch token {
		case "token-a", "new-token-a":
			return githubapi.User{ID: 123, Login: "alice"}, nil
		case "token-b":
			return githubapi.User{ID: 456, Login: "bob"}, nil
		default:
			return githubapi.User{}, errors.New("authentication failed")
		}
	}
	profiles.verify = verify
	ctx := context.Background()
	if _, err := profiles.Add(ctx, "rejected"); err == nil {
		t.Fatal("unverified credentials were accepted")
	}
	a, err := profiles.Add(ctx, "token-a")
	if err != nil {
		t.Fatal(err)
	}
	b, err := profiles.Add(ctx, "token-b")
	if err != nil {
		t.Fatal(err)
	}
	if err := profiles.Rotate(ctx, a.ID, "token-b"); err == nil {
		t.Fatal("rotation changed the profile's GitHub identity")
	}
	if err := profiles.Rotate(ctx, a.ID, "new-token-a"); err != nil {
		t.Fatal(err)
	}
	if err := profiles.Close(); err != nil {
		t.Fatal(err)
	}
	profiles, err = open(ctx, dir, secrets)
	if err != nil {
		t.Fatal(err)
	}
	defer profiles.Close()
	for id, expected := range map[string]string{a.ID: "new-token-a", b.ID: "token-b"} {
		if got, err := profiles.Token(id); err != nil || got != expected {
			t.Errorf("profile %s did not recover its own token: %v", id, err)
		}
	}
	if err := profiles.Remove(a.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := profiles.Token(a.ID); err == nil {
		t.Fatal("removed profile was still available")
	}
	records, err := profiles.List()
	if err != nil || len(records) != 1 || records[0] != b {
		t.Fatalf("removal affected another profile: %v, %v", records, err)
	}
}

func TestDatabaseKeyIsNeverReplacedWhenMissing(t *testing.T) {
	ctx := context.Background()
	dir := filepath.Join(t.TempDir(), "state")
	profiles, err := open(ctx, dir, make(memoryVault))
	if err != nil {
		t.Fatal(err)
	}
	if err := profiles.Close(); err != nil {
		t.Fatal(err)
	}
	empty := make(memoryVault)
	if profiles, err := open(ctx, dir, empty); err == nil {
		profiles.Close()
		t.Fatal("database opened without its key")
	}
	if len(empty) != 0 {
		t.Fatal("a replacement database key was created")
	}
}

func TestNativeVaultRoundTrip(t *testing.T) {
	if os.Getenv("GHRUNNER_TEST_NATIVE_VAULT") != "1" {
		t.Skip("requires a disposable unlocked native vault")
	}
	credentials := nativeVault("io.github.soykot360.vault-integration." + rand.Text())
	id := "test-profile"
	t.Cleanup(func() { _ = credentials.Delete(id) })
	if err := credentials.Set(id, "test-secret"); err != nil {
		t.Fatal(err)
	}
	if secret, err := credentials.Get(id); err != nil || secret != "test-secret" {
		t.Fatalf("vault did not recover the stored secret: %v", err)
	}
	if err := credentials.Delete(id); err != nil {
		t.Fatal(err)
	}
	if _, err := credentials.Get(id); !errors.Is(err, ErrSecretMissing) {
		t.Fatalf("vault did not remove the secret: %v", err)
	}
}
