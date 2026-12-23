package desktopbackend

import (
	"context"
	"errors"
	"slices"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
	"github.com/soykot360/Github-Runner-Manager/internal/toolchain"
)

// ReconfigureRunner changes folders, Docker, start at boot, outbound, labels
// and group in place. Labels and group are changed on GitHub with the account.
func (c *Console) ReconfigureRunner(ctx context.Context, want runners.Request, accountID string, force bool) (*runners.Record, error) {
	rec, err := runners.LoadRecord(want.Name)
	if err != nil {
		return nil, err
	}
	var client *githubapi.Client
	if !slices.Equal(want.Labels, rec.Request.Labels) || want.Group != rec.Request.Group {
		if accountID == "" {
			return nil, errors.New("changing labels or the group needs a connected account")
		}
		if client, err = accountFor(ctx, accountID, firstNonEmpty(rec.Request.Target.Host, "github.com")); err != nil {
			return nil, err
		}
	}
	return runners.ReconfigureRunner(ctx, client, want, force, c.progress(want.Name))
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

// SuperviseJIT runs a JIT runner for jobs jobs (0: until cancelled).
func (c *Console) SuperviseJIT(ctx context.Context, name, accountID string, jobs int) (*runners.Record, error) {
	rec, err := runners.LoadRecord(name)
	if err != nil {
		return nil, err
	}
	if accountID == "" {
		return nil, errors.New("a JIT runner needs a connected account to register for each job")
	}
	source, err := tokenSource(ctx, accountID, "", rec.Request.Target, false)
	if err != nil {
		return nil, err
	}
	return runners.SuperviseJIT(ctx, name, source, jobs, c.progress(name))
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

// ToolchainVersions lists the versions a publisher offers for this computer.
func (c *Console) ToolchainVersions(ctx context.Context, tool string) ([]string, error) {
	cat, err := toolchain.Lookup(tool)
	if err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, 60*time.Second)
	defer cancel()
	return cat.Versions(ctx, runners.ToolPlatform())
}

func (c *Console) ToolchainState() (runners.ToolState, error) { return runners.LoadToolState() }

// ChangeToolchain installs, updates, pins, removes, rolls back or repairs a
// toolchain on runners (none: every runner, administrators only).
func (c *Console) ChangeToolchain(ctx context.Context, req runners.ToolRequest) (runners.ToolState, error) {
	if _, err := toolchain.Lookup(req.Tool); err != nil {
		return runners.ToolState{}, err
	}
	if err := toolchain.ValidSpec(req.Spec); err != nil {
		return runners.ToolState{}, err
	}
	return runners.ChangeToolchain(ctx, req, c.progress("toolchain"))
}

// Audit lists, verifies or exports the audit trail (administrators).
func (c *Console) Audit(ctx context.Context, action string, limit int) (string, error) {
	return runners.Audit(ctx, action, limit)
}

// Access lists, grants or revokes roles (administrators).
func (c *Console) Access(ctx context.Context, action, role, kind, name string) (runners.AccessView, error) {
	return runners.Access(ctx, action, role, kind, name)
}

// PlanFleet compares a fleet file with this computer's runners.
func (c *Console) PlanFleet(text string) ([]runners.FleetChange, error) {
	want, prune, err := runners.ParseFleet([]byte(text))
	if err != nil {
		return nil, err
	}
	have, err := runners.ListStrict()
	if err != nil {
		return nil, err
	}
	return runners.PlanFleet(want, prune, have), nil
}

// ExportFleet returns this computer's managed runners as a fleet file.
func (c *Console) ExportFleet() (string, error) {
	have, err := runners.ListStrict()
	if err != nil {
		return "", err
	}
	data, err := runners.ExportFleet(have)
	return string(data), err
}

// ApplyFleet plans the file again and applies it with the account.
func (c *Console) ApplyFleet(ctx context.Context, text, accountID string, force bool) ([]runners.FleetChange, error) {
	if accountID == "" {
		return nil, errors.New("applying a fleet needs a connected account")
	}
	plan, err := c.PlanFleet(text)
	if err != nil {
		return nil, err
	}
	account := func(ctx context.Context, host string) (*githubapi.Client, error) {
		return accountFor(ctx, accountID, host)
	}
	return runners.ApplyFleet(ctx, plan, account, force, c.progress("fleet"))
}

func (c *Console) WorkflowRuns(ctx context.Context, accountID, repository, status string) ([]githubapi.WorkflowRun, error) {
	return remote(ctx, accountID, func(ctx context.Context, cl *githubapi.Client) ([]githubapi.WorkflowRun, error) {
		return cl.WorkflowRuns(ctx, repository, status, 30)
	})
}

// DispatchWorkflow returns the new run's ID, or 0 where GitHub does not report it.
func (c *Console) DispatchWorkflow(ctx context.Context, accountID, repository, workflow, ref string, inputs map[string]string) (int64, error) {
	return remote(ctx, accountID, func(ctx context.Context, cl *githubapi.Client) (int64, error) {
		return cl.DispatchWorkflow(ctx, repository, workflow, ref, inputs)
	})
}

// WorkflowRunAction cancels a run, or re-runs it (rerun, or rerun-failed).
func (c *Console) WorkflowRunAction(ctx context.Context, accountID, repository string, runID int64, action string) error {
	_, err := remote(ctx, accountID, func(ctx context.Context, cl *githubapi.Client) (struct{}, error) {
		switch action {
		case "cancel":
			return struct{}{}, cl.CancelRun(ctx, repository, runID)
		case "rerun", "rerun-failed":
			return struct{}{}, cl.RerunRun(ctx, repository, runID, action == "rerun-failed")
		}
		return struct{}{}, errors.New("action is cancel, rerun or rerun-failed")
	})
	return err
}
