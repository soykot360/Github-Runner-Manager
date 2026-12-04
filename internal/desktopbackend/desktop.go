// Package desktopbackend exposes the local preview use cases to the Wails UI.
package desktopbackend

import (
	"context"
	"encoding/json"
	"errors"
	"runtime"
	"sync"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
)

type Console struct {
	deviceMu        sync.Mutex
	device          *accounts.DeviceSession
	chooseDirectory func() (string, error)
	chooseBackup    func(restore bool) (string, error)
	chooseUpdate    func(download bool) (string, error)
	emit            func(name string, data any)
}

func New(chooseDirectory func() (string, error), chooseBackup, chooseUpdate func(bool) (string, error)) *Console {
	return &Console{chooseDirectory: chooseDirectory, chooseBackup: chooseBackup, chooseUpdate: chooseUpdate}
}

func (c *Console) Version() string {
	return buildinfo.Version
}

type BackupResult struct {
	Path     string `json:"path"`
	Restored int    `json:"restored_profiles"`
}

func (c *Console) ProfileBackup(ctx context.Context, passphrase string, restore bool) (BackupResult, error) {
	path, err := c.chooseBackup(restore)
	if err != nil || path == "" {
		return BackupResult{}, err
	}
	secret := []byte(passphrase)
	defer clear(secret)
	return withProfiles(ctx, func(p *accounts.Profiles) (BackupResult, error) {
		result := BackupResult{Path: path}
		if restore {
			result.Restored, err = p.Restore(ctx, path, secret)
		} else {
			err = p.Backup(ctx, path, secret)
		}
		return result, err
	})
}

func (c *Console) Accounts(ctx context.Context) ([]state.Account, error) {
	return withProfiles(ctx, (*accounts.Profiles).List)
}

func (c *Console) CheckDatabase(ctx context.Context) error {
	_, err := withProfiles(ctx, func(p *accounts.Profiles) (struct{}, error) {
		return struct{}{}, p.CheckState()
	})
	return err
}

func (c *Console) AddAccount(ctx context.Context, token string) (state.Account, error) {
	return withProfiles(ctx, func(p *accounts.Profiles) (state.Account, error) {
		return p.Add(ctx, token)
	})
}

func (c *Console) CLISessions(ctx context.Context) ([]accounts.CLISession, error) {
	return accounts.CLISessions(ctx)
}

func (c *Console) ConnectCLI(ctx context.Context, host, login string) (state.Account, error) {
	return withProfiles(ctx, func(p *accounts.Profiles) (state.Account, error) {
		return p.AddCLI(ctx, host, login)
	})
}

func (c *Console) RotateAccount(ctx context.Context, id, token string) error {
	_, err := withProfiles(ctx, func(p *accounts.Profiles) (struct{}, error) {
		return struct{}{}, p.Rotate(ctx, id, token)
	})
	return err
}

func (c *Console) RemoveAccount(ctx context.Context, id string) error {
	_, err := withProfiles(ctx, func(p *accounts.Profiles) (struct{}, error) {
		return struct{}{}, p.Remove(id)
	})
	return err
}

func (c *Console) RenameAccount(ctx context.Context, id, name string) error {
	_, err := withProfiles(ctx, func(p *accounts.Profiles) (struct{}, error) {
		return struct{}{}, p.Rename(id, name)
	})
	return err
}

func (c *Console) SetDefaultAccount(ctx context.Context, id string) error {
	_, err := withProfiles(ctx, func(p *accounts.Profiles) (struct{}, error) {
		return struct{}{}, p.SetDefault(id)
	})
	return err
}

func (c *Console) VerifyAccount(ctx context.Context, id string) (githubapi.User, error) {
	client, err := profileClient(ctx, id)
	if err != nil {
		return githubapi.User{}, err
	}
	var user githubapi.User
	err = client.Get(ctx, "/user", &user)
	return user, err
}

func (c *Console) Inventory(ctx context.Context, id, kind, scope, target string) ([]json.RawMessage, error) {
	endpoint, err := inventoryEndpoint(kind, scope, target)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	client, err := profileClient(ctx, id)
	if err != nil {
		return nil, err
	}
	return client.List(ctx, endpoint, kind == "runners")
}

func (c *Console) Groups(ctx context.Context, id, scope, target string) ([]githubapi.RunnerGroup, error) {
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	client, err := profileClient(ctx, id)
	if err != nil {
		return nil, err
	}
	return client.RunnerGroups(ctx, scope, target)
}

func (c *Console) InspectRunner(ctx context.Context, id, scope, target, runnerID string) (githubapi.Runner, error) {
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	client, err := profileClient(ctx, id)
	if err != nil {
		return githubapi.Runner{}, err
	}
	return client.InspectRunner(ctx, scope, target, runnerID)
}

type Download struct {
	Path    string `json:"path"`
	Version string `json:"version"`
}

func (c *Console) DownloadRunner(ctx context.Context) (Download, error) {
	return c.runnerPackage(ctx, runnerpkg.Download)
}

func (c *Console) StageRunner(ctx context.Context) (Download, error) {
	return c.runnerPackage(ctx, runnerpkg.Stage)
}

func (c *Console) runnerPackage(ctx context.Context, action func(context.Context, string, string, string) (string, error)) (Download, error) {
	parent, err := c.chooseDirectory()
	if err != nil || parent == "" {
		return Download{}, err
	}
	path, err := action(ctx, parent, runtime.GOOS, runtime.GOARCH)
	if err != nil {
		return Download{}, err
	}
	return Download{Path: path, Version: runnerpkg.Version}, nil
}

func inventoryEndpoint(kind, scope, target string) (string, error) {
	switch kind {
	case "repositories":
		return "/user/repos", nil
	case "organizations":
		return "/user/orgs", nil
	case "runners":
		return githubapi.RunnerEndpoint(scope, target)
	default:
		return "", errors.New("invalid GitHub inventory view")
	}
}

func profileClient(ctx context.Context, id string) (*githubapi.Client, error) {
	return withProfiles(ctx, func(p *accounts.Profiles) (*githubapi.Client, error) {
		return p.Client(ctx, id)
	})
}

func withProfiles[T any](ctx context.Context, action func(*accounts.Profiles) (T, error)) (T, error) {
	var empty T
	p, err := accounts.Open(ctx)
	if err != nil {
		return empty, err
	}
	value, err := action(p)
	return value, errors.Join(err, p.Close())
}
