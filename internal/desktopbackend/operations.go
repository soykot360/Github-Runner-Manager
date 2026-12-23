package desktopbackend

import (
	"context"
	"errors"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

// ReconfigureRunner changes folders, Docker, start at boot, outbound, labels
// and group in place. Labels and group are changed on GitHub with the account.
func (c *Console) ReconfigureRunner(ctx context.Context, want runners.Request, accountID string, force bool) (*runners.Record, error) {
	rec, err := runners.CheckReconfigure(want)
	if err != nil {
		return nil, err
	}
	if err := changeOnGitHub(ctx, rec, want, accountID); err != nil {
		return nil, err
	}
	return runners.ReconfigureHost(ctx, want, force, c.progress(want.Name))
}

// CloneRunnerRequest copies a runner's settings for a new runner; review and
// add it with PreviewRunner and AddRunner.
func (c *Console) CloneRunnerRequest(source, name string) (runners.Request, error) {
	return runners.CloneRequest(source, name)
}

// AdoptCandidate is a runner set up by hand, ready to be taken over.
type AdoptCandidate struct {
	Request runners.Request `json:"request"`
	Busy    bool            `json:"busy"`
	Checked bool            `json:"checked"` // labels and busy state were read from GitHub
}

// AdoptRunnerRequest reads a hand-made runner folder. With an account it
// also reads the runner's custom labels and whether it is running a job.
func (c *Console) AdoptRunnerRequest(ctx context.Context, folder, accountID string) (AdoptCandidate, error) {
	req, err := runners.AdoptRequest(folder, nil)
	if err != nil {
		return AdoptCandidate{}, err
	}
	return adoptCandidate(ctx, req, accountID)
}

func adoptCandidate(ctx context.Context, req runners.Request, accountID string) (AdoptCandidate, error) {
	out := AdoptCandidate{Request: req}
	if accountID == "" {
		return out, nil
	}
	found, err := remote(ctx, accountID, func(ctx context.Context, cl *githubapi.Client) (*githubapi.Runner, error) {
		return runners.FindRemote(ctx, cl, req.Target, req.Name)
	})
	if err != nil {
		return out, err
	}
	for _, l := range found.Labels {
		if l.Type == "custom" {
			out.Request.Labels = append(out.Request.Labels, l.Name)
		}
	}
	out.Busy, out.Checked = found.Busy, true
	return out, nil
}

// BulkRunners applies one action to several runners under one authorization.
func (c *Console) BulkRunners(ctx context.Context, action string, names []string, force bool, version string) ([]runners.HelperResult, error) {
	if len(names) == 0 {
		return nil, errors.New("choose at least one runner")
	}
	reqs, err := runners.BulkRequests(action, names, force, version)
	if err != nil {
		return nil, err
	}
	results, err := runners.Batch(ctx, reqs, c.progress("bulk"))
	return bulkResults(results, err, len(reqs))
}

// bulkResults drops the summary error once every runner has its own result: a
// rejected call would lose which runners failed and why.
func bulkResults(results []runners.HelperResult, err error, want int) ([]runners.HelperResult, error) {
	if len(results) == want {
		return results, nil
	}
	return results, err
}

// HostHealth reports memory, load, disks, services and alerts; with an
// account it includes GitHub's state of each runner.
func (c *Console) HostHealth(ctx context.Context, accountID string) (runners.Health, error) {
	items, err := c.LocalRunners(ctx, accountID)
	if err != nil {
		return runners.Health{}, err
	}
	return runners.HostHealth(items), nil
}

// Preflight checks this computer before setting up a runner for url.
func (c *Console) Preflight(ctx context.Context, url, workspace string) ([]runners.Check, error) {
	t, err := runners.ParseTarget(url)
	if err != nil {
		return nil, err
	}
	return runners.Preflight(ctx, runners.Request{Target: t, Name: c.RunnerDefaults().Name, Workspace: workspace}), nil
}
