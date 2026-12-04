package desktopbackend

import (
	"context"
	"errors"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
)

func (c *Console) ProbeCredential(ctx context.Context, token, scope, owner, repo string) (githubapi.AccessReport, error) {
	client, err := githubapi.New(token)
	if err != nil {
		return githubapi.AccessReport{}, err
	}
	ctx, cancel := context.WithTimeout(ctx, 45*time.Second)
	defer cancel()
	return client.ValidateAccess(ctx, scope, owner, repo)
}

func (c *Console) ProbeAccount(ctx context.Context, id, scope, owner, repo string) (githubapi.AccessReport, error) {
	client, err := profileClient(ctx, id)
	if err != nil {
		return githubapi.AccessReport{}, err
	}
	ctx, cancel := context.WithTimeout(ctx, 45*time.Second)
	defer cancel()
	return client.ValidateAccess(ctx, scope, owner, repo)
}

func (c *Console) UpdatePreferences(ctx context.Context) (appupdate.Preferences, error) {
	return appupdate.ReadPreferences(ctx)
}

func (c *Console) SaveUpdatePreferences(ctx context.Context, channel string, hours int) error {
	return appupdate.SetPreferences(ctx, appupdate.Preferences{Channel: channel, Hours: hours})
}

func (c *Console) CheckUpdate(ctx context.Context) (appupdate.Result, error) {
	prefs, err := appupdate.ReadPreferences(ctx)
	if err != nil {
		return appupdate.Result{}, err
	}
	return appupdate.Check(ctx, buildinfo.Version, prefs.Channel, "desktop")
}

func (c *Console) UpdatePackage(ctx context.Context, download bool) (appupdate.Result, error) {
	path, err := c.chooseUpdate(download)
	if err != nil || path == "" {
		return appupdate.Result{}, err
	}
	if !download {
		prefs, err := appupdate.ReadPreferences(ctx)
		if err != nil {
			return appupdate.Result{}, err
		}
		return appupdate.VerifyPackage(ctx, buildinfo.Version, prefs.Channel, "desktop", path)
	}
	result, err := c.CheckUpdate(ctx)
	if err != nil || result.Artifact == nil {
		return result, err
	}
	return appupdate.Download(ctx, result, path)
}

// InstallUpdate relaunches the updated Desktop. The UI then closes this process.
func (c *Console) InstallUpdate(ctx context.Context, version, source, digest string) (appupdate.Result, error) {
	result, err := c.CheckUpdate(ctx)
	if err != nil {
		return result, err
	}
	if !matchesReviewedUpdate(result, version, source, digest) {
		return result, errors.New("the available update changed. Check for updates and review it before installing")
	}
	return appupdate.Install(ctx, result, "desktop")
}

func matchesReviewedUpdate(result appupdate.Result, version, source, digest string) bool {
	return result.Status == "available" && result.Artifact != nil &&
		version != "" && version == result.Version &&
		source != "" && source == result.Source &&
		digest != "" && digest == result.Artifact.SHA256
}

func (c *Console) BrowserAuthorizationConfigured() bool {
	return accounts.DeviceConfigured()
}

func (c *Console) StartBrowserAuthorization(ctx context.Context, privateRepos bool) (accounts.DevicePrompt, error) {
	session, err := accounts.StartDevice(ctx, privateRepos)
	if err != nil {
		return accounts.DevicePrompt{}, err
	}
	c.deviceMu.Lock()
	defer c.deviceMu.Unlock()
	if err := ctx.Err(); err != nil {
		return accounts.DevicePrompt{}, err
	}
	c.device = session
	return session.Prompt, nil
}

func (c *Console) FinishBrowserAuthorization(ctx context.Context, id string) (state.Account, error) {
	c.deviceMu.Lock()
	session := c.device
	if session == nil || session.Prompt.ID != id {
		c.deviceMu.Unlock()
		return state.Account{}, errors.New("authorization session has expired or was replaced. Start again")
	}
	c.device = nil
	c.deviceMu.Unlock()

	token, err := session.Wait(ctx)
	if err != nil {
		return state.Account{}, err
	}
	return c.AddAccount(ctx, token)
}
