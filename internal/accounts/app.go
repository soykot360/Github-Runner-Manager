package accounts

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/google/uuid"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
)

// MethodApp marks a profile that acts as a GitHub App installation.
const MethodApp = "app"

// appSecret is what the OS vault holds for an App profile. The key is kept as
// base64 DER so it fits Windows Credential Manager's 2560-byte limit.
type appSecret struct {
	AppID        int64  `json:"app_id"`
	Key          string `json:"key"`
	Installation int64  `json:"installation_id"`
	Account      string `json:"account"`
	Target       string `json:"target"` // "Organization" or "User"
}

func decodeApp(secret, host string) (githubapi.App, appSecret, error) {
	var s appSecret
	if err := json.Unmarshal([]byte(secret), &s); err != nil || s.AppID <= 0 || s.Installation <= 0 {
		return githubapi.App{}, s, errors.New("the saved GitHub App credential is damaged; add the App again")
	}
	key, err := githubapi.ParseAppKey([]byte(s.Key))
	if err != nil {
		return githubapi.App{}, s, err
	}
	return githubapi.App{ID: s.AppID, Key: key, Host: hostOrCloud(host)}, s, nil
}

func appClient(secret, host string) (*githubapi.Client, error) {
	app, s, err := decodeApp(secret, host)
	if err != nil {
		return nil, err
	}
	return app.Installation(s.Installation, githubapi.User{Login: s.Account, ID: s.Installation}, s.Target)
}

// AppInstallations reads an App and where it is installed, to choose one.
// The key is not saved.
func AppInstallations(ctx context.Context, host string, appID int64, keyPEM []byte) (githubapi.AppInfo, []githubapi.Installation, error) {
	key, err := githubapi.ParseAppKey(keyPEM)
	if err != nil {
		return githubapi.AppInfo{}, nil, err
	}
	return githubapi.App{ID: appID, Key: key, Host: hostOrCloud(host)}.Describe(ctx)
}

// AddApp saves a GitHub App profile acting through one installation, after
// checking with GitHub that the key belongs to the App and the installation exists.
func (p *Profiles) AddApp(ctx context.Context, host string, appID int64, keyPEM []byte, installation int64) (state.Account, error) {
	if host == "github.com" {
		host = ""
	}
	info, installs, err := p.describeApp(ctx, host, appID, keyPEM)
	if err != nil {
		return state.Account{}, err
	}
	var found *githubapi.Installation
	for i := range installs {
		if installs[i].ID == installation {
			found = &installs[i]
		}
	}
	if found == nil {
		return state.Account{}, fmt.Errorf("%s is not installed there; install it on the repository or organization first", info.Name)
	}
	existing, err := p.List()
	if err != nil {
		return state.Account{}, err
	}
	for _, a := range existing {
		if a.Method == MethodApp && a.Host == host && a.GitHubID == installation {
			return state.Account{}, errors.New("this App installation is already saved as " + a.Login)
		}
	}
	key, _ := githubapi.ParseAppKey(keyPEM)
	secret, err := json.Marshal(appSecret{AppID: appID, Key: githubapi.EncodeAppKey(key), Installation: installation, Account: found.Account.Login, Target: found.Target})
	if err != nil {
		return state.Account{}, err
	}
	id, err := uuid.NewRandom()
	if err != nil {
		return state.Account{}, err
	}
	account := state.Account{
		ID: id.String(), Login: appLogin(info.Slug, found.Account.Login), GitHubID: installation, Host: host, Method: MethodApp,
	}
	return account, p.store(account, string(secret))
}

// appLogin names an App profile by App and installation account, e.g.
// "runner-app on octo-org"; GitHubID holds the installation ID.
func appLogin(slug, account string) string {
	return strings.TrimSpace(slug + " on " + account)
}

// RotateAppKey replaces an App profile's private key after GitHub accepts the new one.
func (p *Profiles) RotateAppKey(ctx context.Context, id string, keyPEM []byte) error {
	account, err := p.find(id)
	if err != nil {
		return err
	}
	if account.Method != MethodApp {
		return errors.New("this profile is not a GitHub App")
	}
	secret, err := p.vault.Get(id)
	if err != nil {
		return err
	}
	app, saved, err := decodeApp(secret, account.Host)
	if err != nil {
		return err
	}
	_, installs, err := p.describeApp(ctx, account.Host, app.ID, keyPEM)
	if err != nil {
		return err
	}
	for _, i := range installs {
		if i.ID == saved.Installation {
			key, _ := githubapi.ParseAppKey(keyPEM)
			saved.Key = githubapi.EncodeAppKey(key)
			data, err := json.Marshal(saved)
			if err != nil {
				return err
			}
			return p.vault.Set(id, string(data))
		}
	}
	return errors.New("the new key works, but the App is no longer installed where this profile points")
}
