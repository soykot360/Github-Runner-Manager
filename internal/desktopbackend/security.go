package desktopbackend

import (
	"context"
	"path/filepath"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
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
	dir, err := c.chooseDirectory()
	if err != nil || dir == "" {
		return appupdate.Result{}, err
	}
	result, err := c.CheckUpdate(ctx)
	if err != nil || result.Artifact == nil {
		return result, err
	}
	if download {
		return appupdate.Download(ctx, result, dir)
	}
	return appupdate.VerifyFile(result, filepath.Join(dir, result.Artifact.Name))
}
