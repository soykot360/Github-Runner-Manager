package desktopbackend

import (
	"context"
	"encoding/json"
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

type waitID struct{}

// whenIdle makes the calls made with it wait for a job, and reports under id
// when waiting starts and ends.
func (c *Console) whenIdle(ctx context.Context, id string) context.Context {
	return context.WithValue(runners.WhenIdle(ctx, c.progress(id)), waitID{}, id)
}

// WhenIdle runs one of the calls that change a runner once its job has
// finished. Cancelling the call stops waiting; progress under id tells when
// it is waiting.
func (c *Console) WhenIdle(ctx context.Context, id, method string, args []json.RawMessage) (any, error) {
	call, ok := map[string]any{"ControlRunner": c.ControlRunner, "RepairRunner": c.RepairRunner, "UpdateRunner": c.UpdateRunner,
		"BulkRunners": c.BulkRunners, "ReconfigureRunner": c.ReconfigureRunner, "CleanRunner": c.CleanRunner}[method]
	if !ok {
		return nil, errors.New("this cannot wait for a running job")
	}
	return invoke(c.whenIdle(ctx, id), call, args)
}

// PlanRunnerRegister lists what registering a runner again changes.
func (c *Console) PlanRunnerRegister(name string) ([]runners.ReviewItem, error) {
	return runners.PlanRegister(name)
}

// RegisterRunner registers a runner again that GitHub no longer has. The
// account requests the registration token; otherwise it is the pasted one.
func (c *Console) RegisterRunner(ctx context.Context, name, accountID, token string, force bool) (*runners.Record, error) {
	rec, err := runners.LoadRecord(name)
	if err != nil {
		return nil, err
	}
	if accountID != "" {
		if token, err = mintToken(ctx, accountID, rec.Request.Target, false); err != nil {
			return nil, err
		}
	}
	return runners.RegisterHost(ctx, name, token, force, c.progress(name))
}

// PlanRunnerClean lists what cleaning the work folder deletes and keeps.
func (c *Console) PlanRunnerClean(name string) ([]runners.ReviewItem, error) {
	return runners.PlanClean(name)
}

// CleanRunner deletes what jobs left in the work folder and says what it freed.
func (c *Console) CleanRunner(ctx context.Context, name string, force bool) (string, error) {
	return runners.CleanHost(ctx, name, force, c.progress(name))
}

// PlanRunnerRename lists what a rename changes, changing nothing.
func (c *Console) PlanRunnerRename(name, to string) ([]runners.ReviewItem, error) {
	return runners.PlanRename(name, to)
}

// RenameRunner gives a runner a new name here and on GitHub. The account
// requests the two tokens; otherwise they are the ones pasted from GitHub.
func (c *Console) RenameRunner(ctx context.Context, name, to, accountID, registration, removal string, force bool) (*runners.Record, error) {
	rec, err := runners.LoadRecord(name)
	if err != nil {
		return nil, err
	}
	want, registration, removal, err := prepareRename(ctx, rec, to, accountID, registration, removal, force)
	if err != nil {
		return nil, err
	}
	return runners.RenameHost(ctx, name, want, registration, removal, force, c.progress(name))
}

func prepareRename(ctx context.Context, rec *runners.Record, to, account, registration, removal string, force bool) (runners.Request, string, string, error) {
	if account == "" {
		want, err := runners.RenamedWith(rec, to)
		return want, registration, removal, err
	}
	client, err := accountFor(ctx, account, rec.Request.Target.Host)
	if err != nil {
		return runners.Request{}, "", "", err
	}
	return runners.PrepareRename(ctx, client, rec, to, force)
}

// ScaleReview is a plan for the number of jobs at the same time, with what it
// changes in words.
type ScaleReview struct {
	runners.ScalePlan
	Review []runners.ReviewItem `json:"review"`
}

// PlanRunnerScale works out the copies to add or remove so that a runner takes
// jobs jobs at the same time, changing nothing.
func (c *Console) PlanRunnerScale(name string, jobs int) (ScaleReview, error) {
	plan, err := runners.PlanScale(name, jobs)
	if err != nil {
		return ScaleReview{}, err
	}
	items, err := plan.Review(name)
	return ScaleReview{ScalePlan: plan, Review: items}, err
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
	reqs, err := runners.BulkRequests(action, names, force, version, runners.RemoveOptions{Force: force})
	if err != nil {
		return nil, err
	}
	results, err := runners.Batch(ctx, reqs, c.progress("bulk"))
	for i, r := range results {
		if r.Error == "" && i < len(names) {
			c.expectStopped(action, names[i])
		}
	}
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
