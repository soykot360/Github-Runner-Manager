package accounts

import (
	"context"
	"crypto/rand"
	"crypto/rsa"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"path/filepath"
	"strings"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
)

func pemKey(t *testing.T) []byte {
	t.Helper()
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	return pem.EncodeToMemory(&pem.Block{Type: "RSA PRIVATE KEY", Bytes: x509.MarshalPKCS1PrivateKey(key)})
}

func TestAppAndEnterpriseProfiles(t *testing.T) {
	secrets := make(memoryVault)
	p, err := open(context.Background(), filepath.Join(t.TempDir(), "state"), secrets)
	if err != nil {
		t.Fatal(err)
	}
	defer p.Close()
	var hosts []string
	p.verify = func(_ context.Context, host, token string) (githubapi.User, error) {
		hosts = append(hosts, host)
		if token != "ghes-token" {
			return githubapi.User{}, errors.New("authentication failed")
		}
		return githubapi.User{ID: 9, Login: "carol"}, nil
	}
	p.describeApp = func(_ context.Context, host string, id int64, key []byte) (githubapi.AppInfo, []githubapi.Installation, error) {
		if _, err := githubapi.ParseAppKey(key); err != nil {
			return githubapi.AppInfo{}, nil, err
		}
		return githubapi.AppInfo{ID: id, Slug: "runner-app", Name: "Runner App"}, []githubapi.Installation{{ID: 77, Account: githubapi.User{Login: "octo-org"}}}, nil
	}
	ctx := context.Background()

	ghes, err := p.AddForHost(ctx, "ghe.example.com", "ghes-token")
	if err != nil || ghes.Host != "ghe.example.com" || hosts[0] != "ghe.example.com" {
		t.Fatalf("GHES token profile: %+v %v %v", ghes, hosts, err)
	}
	key := pemKey(t)
	if _, err := p.AddApp(ctx, "", 1234, key, 5); err == nil || !strings.Contains(err.Error(), "not installed") {
		t.Fatalf("an installation the App does not have was accepted: %v", err)
	}
	app, err := p.AddApp(ctx, "github.com", 1234, key, 77)
	if err != nil {
		t.Fatal(err)
	}
	if app.Method != MethodApp || app.Host != "" || app.GitHubID != 77 || app.Login != "runner-app on octo-org" {
		t.Fatalf("app profile %+v", app)
	}
	if _, err := p.AddApp(ctx, "", 1234, key, 77); err == nil {
		t.Fatal("the same installation was saved twice")
	}
	stored := secrets[app.ID]
	if strings.Contains(stored, "BEGIN") || len(stored) > 2560 {
		t.Fatalf("vault secret not in compact form (%d bytes)", len(stored))
	}
	if _, err := p.Token(app.ID); err == nil {
		t.Fatal("an App profile handed out a fixed token")
	}
	if c, err := p.Client(ctx, app.ID); err != nil || c == nil {
		t.Fatalf("App client: %v", err)
	}
	if err := p.RotateAppKey(ctx, app.ID, pemKey(t)); err != nil || secrets[app.ID] == stored {
		t.Fatalf("key rotation: %v", err)
	}
	if err := p.Rotate(ctx, app.ID, "ghp_x"); err == nil {
		t.Fatal("a token replaced an App key")
	}
	for _, a := range []state.Account{app, ghes} {
		if !validProvider(a) {
			t.Fatalf("backup would refuse %+v", a)
		}
	}
	if validProvider(state.Account{Method: "", Host: "github.com"}) || validProvider(state.Account{Method: "oauth"}) {
		t.Fatal("backup accepted an invalid provider")
	}
	if err := p.Remove(app.ID); err != nil {
		t.Fatal(err)
	}
	if _, ok := secrets[app.ID]; ok {
		t.Fatal("App key left in the vault after removal")
	}
}
