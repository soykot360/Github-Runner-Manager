// Package desktopbackend exposes the local preview use cases to the Wails UI.
package desktopbackend

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"sync"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
	cryptovault "github.com/soykot360/Github-Runner-Manager/internal/vault"
)

type Console struct {
	deviceMu        sync.Mutex
	device          *accounts.DeviceSession
	chooseDirectory func() (string, error)
	chooseBackup    func(restore bool, kind string) (string, error) // kind: profiles or runner state
	chooseUpdate    func(download bool) (string, error)
	chooseKey       func() (string, error)
	emit            func(name string, data any)
	keyMu           sync.Mutex
	appKey          []byte
}

// WithKeyChooser adds the file dialog used to pick a GitHub App private key.
func WithKeyChooser(c *Console, choose func() (string, error)) *Console {
	c.chooseKey = choose
	return c
}

func New(chooseDirectory func() (string, error), chooseBackup func(bool, string) (string, error), chooseUpdate func(bool) (string, error)) *Console {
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
	path, err := c.chooseBackup(restore, "profiles")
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

// RunnerStateResult is what saving or restoring runner state did.
type RunnerStateResult struct {
	Path    string                 `json:"path"`
	Runners int                    `json:"runners,omitempty"`
	Report  *runners.RestoreReport `json:"report,omitempty"`
}

// RunnerState saves an encrypted backup of the runner journals, roles and
// saved permissions through the helper, or restores one. A version 1 file
// needs no passphrase.
func (c *Console) RunnerState(ctx context.Context, passphrase string, restore bool) (RunnerStateResult, error) {
	path, err := c.chooseBackup(restore, "runner state")
	if err != nil || path == "" {
		return RunnerStateResult{}, err
	}
	secret := []byte(passphrase)
	defer clear(secret)
	result := RunnerStateResult{Path: path}
	if restore {
		data, err := readState(path)
		if err != nil {
			return result, err
		}
		b, err := runners.OpenStateBackup(data, secret)
		if err != nil {
			return result, err
		}
		report, err := runners.RestoreState(ctx, b)
		result.Report = &report
		return result, err
	}
	if err := cryptovault.CheckPassphrase(secret); err != nil { // before asking for authorization
		return result, err
	}
	b, err := runners.BackupState(ctx)
	if err != nil {
		return result, err
	}
	data, err := runners.SealStateBackup(b, secret)
	if err != nil {
		return result, err
	}
	f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return result, err
	}
	_, werr := f.Write(data)
	if err := errors.Join(werr, f.Sync(), f.Close()); err != nil {
		_ = os.Remove(path)
		return result, err
	}
	result.Runners = len(b.Records)
	return result, nil
}

func readState(path string) ([]byte, error) {
	f, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer f.Close()
	data, err := io.ReadAll(io.LimitReader(f, int64(runners.MaxStateFile)+1))
	if err == nil && len(data) > runners.MaxStateFile {
		err = errors.New("the file is larger than a runner state backup can be")
	}
	return data, err
}

// RotateDatabaseKey re-encrypts the account database with a new key.
func (c *Console) RotateDatabaseKey(ctx context.Context) error {
	_, err := withProfiles(ctx, func(p *accounts.Profiles) (struct{}, error) {
		return struct{}{}, p.RotateKey()
	})
	return err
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

// AddAccount saves a personal access token for host ("" or github.com, or an Enterprise host).
func (c *Console) AddAccount(ctx context.Context, token, host string) (state.Account, error) {
	return withProfiles(ctx, func(p *accounts.Profiles) (state.Account, error) {
		return p.AddForHost(ctx, host, token)
	})
}

// AppKey is a GitHub App private key the person chose. Only the file name
// reaches the window; the key stays in the backend until the App is saved.
type AppKey struct {
	Name string `json:"name"`
}

// AppChoice is what the window needs to pick an installation.
type AppChoice struct {
	App           githubapi.AppInfo        `json:"app"`
	Installations []githubapi.Installation `json:"installations"`
}

// ChooseAppKey opens a file dialog for the App's .pem and keeps the key in memory.
func (c *Console) ChooseAppKey() (AppKey, error) {
	if c.chooseKey == nil {
		return AppKey{}, errors.New("choosing files is not available here")
	}
	path, err := c.chooseKey()
	if err != nil || path == "" {
		return AppKey{}, err
	}
	data, err := readAppKey(path)
	if err != nil {
		return AppKey{}, err
	}
	if _, err := githubapi.ParseAppKey(data); err != nil {
		clear(data)
		return AppKey{}, err
	}
	c.keyMu.Lock()
	clear(c.appKey)
	c.appKey = data
	c.keyMu.Unlock()
	return AppKey{Name: filepath.Base(path)}, nil
}

func (c *Console) chosenKey() ([]byte, error) {
	c.keyMu.Lock()
	defer c.keyMu.Unlock()
	if len(c.appKey) == 0 {
		return nil, errors.New("choose the App's private key file first")
	}
	return append([]byte(nil), c.appKey...), nil
}

// ForgetAppKey drops a chosen key, e.g. when the dialog closes.
func (c *Console) ForgetAppKey() {
	c.keyMu.Lock()
	clear(c.appKey)
	c.appKey = nil
	c.keyMu.Unlock()
}

// AppInstallations reads the App and where it is installed, using the chosen key.
func (c *Console) AppInstallations(ctx context.Context, host string, appID int64) (AppChoice, error) {
	key, err := c.chosenKey()
	if err != nil {
		return AppChoice{}, err
	}
	defer clear(key)
	ctx, cancel := context.WithTimeout(ctx, 30*time.Second)
	defer cancel()
	info, installs, err := accounts.AppInstallations(ctx, host, appID, key)
	return AppChoice{App: info, Installations: installs}, err
}

// AddApp saves the App installation as an account and forgets the chosen key.
func (c *Console) AddApp(ctx context.Context, host string, appID, installation int64) (state.Account, error) {
	key, err := c.chosenKey()
	if err != nil {
		return state.Account{}, err
	}
	defer clear(key)
	account, err := withProfiles(ctx, func(p *accounts.Profiles) (state.Account, error) {
		return p.AddApp(ctx, host, appID, key, installation)
	})
	if err == nil {
		c.ForgetAppKey()
	}
	return account, err
}

// RotateAppKey replaces an App account's key with the chosen one.
func (c *Console) RotateAppKey(ctx context.Context, id string) error {
	key, err := c.chosenKey()
	if err != nil {
		return err
	}
	defer clear(key)
	_, err = withProfiles(ctx, func(p *accounts.Profiles) (struct{}, error) {
		return struct{}{}, p.RotateAppKey(ctx, id, key)
	})
	if err == nil {
		c.ForgetAppKey()
	}
	return err
}

func readAppKey(path string) ([]byte, error) {
	info, err := os.Stat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() || info.Size() > 16<<10 {
		return nil, errors.New("choose the App's .pem private key file")
	}
	return os.ReadFile(path)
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
	return client.Self(ctx)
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
	switch kind {
	case "repositories":
		return client.Repositories(ctx)
	case "organizations":
		return client.Organizations(ctx)
	}
	return client.List(ctx, endpoint, true)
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
