package desktopbackend

import (
	"context"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
	"os"
	"regexp"
	"runtime"
	"strings"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/accounts"
	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

// ProgressEvent is emitted to the window while a runner operation runs.
const ProgressEvent = "runner:progress"

// WithEmitter lets the backend stream setup progress to the window.
func WithEmitter(c *Console, emit func(name string, data any)) *Console {
	c.emit = emit
	return c
}

func (c *Console) progress(name string) runners.Progress {
	return func(s runners.Step) {
		if c.emit != nil {
			c.emit(ProgressEvent, map[string]any{"runner": name, "step": s})
		}
	}
}

// RunnerDefaults describes what this computer supports, for the Add Runner form.
type RunnerDefaults struct {
	Name      string             `json:"name"`
	OS        string             `json:"os"`
	Base      string             `json:"base"`
	Docker    runners.DockerInfo `json:"docker"`
	Supported bool               `json:"supported"`
	Reason    string             `json:"reason,omitempty"`
	// RunnerVersion is the runner release this app installs by default.
	RunnerVersion string `json:"runner_version"`
}

var hostnameChars = regexp.MustCompile(`[^A-Za-z0-9._-]+`)

func (c *Console) RunnerDefaults() RunnerDefaults {
	h, _ := os.Hostname()
	name := strings.Trim(hostnameChars.ReplaceAllString(strings.Split(h, ".")[0], "-"), "-._")
	if name == "" {
		name = "runner"
	}
	if len(name) > 40 {
		name = name[:40]
	}
	d := RunnerDefaults{Name: name, OS: runtime.GOOS, Base: runners.Base, Supported: true, RunnerVersion: runnerpkg.Version}
	d.Docker, _ = runners.NativeHost().Docker()
	return d
}

// TargetInfo is a parsed runner target with what each credential path needs.
type TargetInfo struct {
	Target      runners.Target `json:"target"`
	URL         string         `json:"url"`
	SettingsURL string         `json:"settings_url"`
	Permission  string         `json:"permission"`
	DefaultUser string         `json:"default_user,omitempty"`
}

func (c *Console) ParseRunnerTarget(raw, name string) (TargetInfo, error) {
	t, err := runners.ParseTarget(raw)
	if err != nil {
		return TargetInfo{}, err
	}
	return TargetInfo{Target: t, URL: t.URL(), SettingsURL: t.SettingsURL(), Permission: githubapi.RequiredPermission(t.Scope), DefaultUser: runners.DefaultUser(name)}, nil
}

// PreviewRunner validates the settings and lists every change, without a token.
func (c *Console) PreviewRunner(req runners.Request, accountID string) (runners.Plan, error) {
	credential := "Registration token from " + req.Target.SettingsURL()
	if accountID != "" {
		credential = "Saved account; it requests a registration token just before registering (" + githubapi.RequiredPermission(req.Target.Scope) + ")"
	}
	return runners.Preview(req, credential)
}

// accountFor returns a github.com client for a saved account. host comes from
// the runner's record; an Enterprise host saved by an older version is refused.
func accountFor(ctx context.Context, id, host string) (*githubapi.Client, error) {
	if host != "github.com" {
		return nil, githubapi.RemovedHost(host)
	}
	return withProfiles(ctx, func(p *accounts.Profiles) (*githubapi.Client, error) {
		return p.Client(ctx, id)
	})
}

func firstNonEmpty(values ...string) string {
	for _, v := range values {
		if v != "" {
			return v
		}
	}
	return ""
}

func tokenSource(ctx context.Context, accountID, token string, t runners.Target, removal bool) (runners.TokenSource, error) {
	if accountID == "" {
		return runners.StaticToken(token), nil
	}
	// The account is opened only when a token is actually needed.
	return func(ctx context.Context) (string, error) {
		client, err := accountFor(ctx, accountID, t.Host)
		if err != nil {
			return "", err
		}
		return runners.AccountToken(client, t, removal)(ctx)
	}, nil
}

// AddRunner sets up or resumes a runner. With accountID the account requests
// the registration token; otherwise token is the one pasted from GitHub.
// Cancelling the call stops before the next step; retry resumes.
func (c *Console) AddRunner(ctx context.Context, req runners.Request, accountID, token string) (*runners.Record, error) {
	source, err := tokenSource(ctx, accountID, token, req.Target, false)
	if err != nil {
		return nil, err
	}
	return runners.Add(ctx, req, source, c.progress(req.Name))
}

// LocalRunners lists runners set up on this computer. With accountID it also
// reads each runner's GitHub state; failures are reported per runner.
func (c *Console) LocalRunners(ctx context.Context, accountID string) ([]runners.Status, error) {
	items, err := runners.Inventory()
	if err != nil {
		return items, err
	}
	return withGitHubState(ctx, items, accountID), nil
}

// withGitHubState adds what GitHub reports about each runner.
func withGitHubState(ctx context.Context, items []runners.Status, accountID string) []runners.Status {
	if accountID == "" {
		return items
	}
	for i := range items {
		t := items[i].Record.Request.Target
		lookup, cancel := context.WithTimeout(ctx, 20*time.Second)
		client, err := accountFor(lookup, accountID, t.Host)
		if err == nil {
			items[i].GitHub, err = runners.FindRemote(lookup, client, t, items[i].Record.Request.Name)
		}
		cancel()
		if err != nil {
			items[i].Problem = strings.TrimSpace(items[i].Problem + " GitHub: " + err.Error())
		}
	}
	return items
}

func (c *Console) ControlRunner(ctx context.Context, name, action string, force bool) error {
	err := runners.ControlRunner(ctx, name, action, force)
	if err == nil {
		c.expectStopped(action, name)
	}
	return err
}

// RepairRunner reapplies setup; force goes ahead while a job may be running.
func (c *Console) RepairRunner(ctx context.Context, name string, force bool) (*runners.Record, error) {
	return runners.RepairRunner(ctx, name, force, c.progress(name))
}

// PlanRunnerUpdate reviews an update to version ("latest", exact, or "" for
// the pinned one) or a rollback, changing nothing.
func (c *Console) PlanRunnerUpdate(ctx context.Context, name, version string, rollback bool) ([]runners.ReviewItem, error) {
	return runners.PlanUpdate(ctx, name, version, rollback)
}

// UpdateRunner switches a runner to another verified official version, or
// back to the one the last update replaced.
func (c *Console) UpdateRunner(ctx context.Context, name, version string, rollback, force bool) (*runners.Record, error) {
	if rollback {
		return runners.RollbackRunnerVersion(ctx, name, force, c.progress(name))
	}
	if version == "latest" {
		v, err := runnerpkg.Latest(ctx)
		if err != nil {
			return nil, err
		}
		version = v
	}
	return runners.UpdateRunnerVersion(ctx, name, version, force, c.progress(name))
}

// PlanRunnerControl describes a service action (start, stop, restart, enable,
// disable) or a repair before it runs, changing nothing.
func (c *Console) PlanRunnerControl(name, action string) ([]runners.ReviewItem, error) {
	if action == "repair" {
		return runners.PlanRepair(name)
	}
	return runners.PlanControl(name, action)
}

// PlanRunnerRemoval lists what removal would change and keep, changing nothing.
func (c *Console) PlanRunnerRemoval(name string, opts runners.RemoveOptions) ([]runners.ReviewItem, error) {
	return runners.PlanRemoval(name, opts)
}

// RemoveRunner applies the removal choices; unregistering uses the account or
// the removal token pasted from GitHub.
func (c *Console) RemoveRunner(ctx context.Context, name string, opts runners.RemoveOptions, accountID, token string) (*runners.Record, error) {
	rec, err := runners.LoadRecord(name)
	if err != nil && !opts.Force {
		return nil, err
	}
	if err != nil { // a damaged record names no target to unregister from
		opts.Unregister = false
	}
	var source runners.TokenSource
	if opts.Unregister {
		if source, err = tokenSource(ctx, accountID, token, rec.Request.Target, true); err != nil {
			return nil, err
		}
	}
	opts.Token = ""
	rec, err = runners.Uninstall(ctx, name, opts, source, c.progress(name))
	if err != nil {
		return rec, err
	}
	return deleteLeftOver(ctx, rec, opts, accountID), nil
}

// deleteLeftOver finishes a forced removal with the account, when the runner
// could not unregister itself.
func deleteLeftOver(ctx context.Context, rec *runners.Record, opts runners.RemoveOptions, accountID string) *runners.Record {
	if accountID == "" || rec == nil || !opts.Unregister || !rec.Registered || len(rec.Left) == 0 {
		return rec
	}
	client, err := accountFor(ctx, accountID, rec.Request.Target.Host)
	if err == nil {
		err = runners.DeleteLeftOver(ctx, client, rec)
	}
	if err != nil {
		rec.Left = append(rec.Left, "GitHub: "+err.Error())
	}
	return rec
}

func (c *Console) RunnerLogs(ctx context.Context, name string) (string, error) {
	return runners.RunnerLogs(ctx, name, 300)
}

// RunnerDependencies lists the runtime libraries InstallRunnerDependencies
// would install, without changing anything. Hosts without apt get advice.
func (c *Console) RunnerDependencies() ([]string, error) {
	return runners.NativeHost().MissingDependencies(nil)
}

func (c *Console) InstallRunnerDependencies(ctx context.Context) (string, error) {
	return runners.InstallDependencies(ctx)
}

func remote[T any](ctx context.Context, accountID string, action func(context.Context, *githubapi.Client) (T, error)) (T, error) {
	var empty T
	ctx, cancel := context.WithTimeout(ctx, 60*time.Second)
	defer cancel()
	client, err := accountFor(ctx, accountID, "github.com")
	if err != nil {
		return empty, err
	}
	return action(ctx, client)
}

// SetRunnerLabels replaces custom labels; GitHub keeps the built-in ones.
func (c *Console) SetRunnerLabels(ctx context.Context, accountID, scope, target, runnerID string, labels []string) ([]githubapi.RunnerLabel, error) {
	return remote(ctx, accountID, func(ctx context.Context, cl *githubapi.Client) ([]githubapi.RunnerLabel, error) {
		return cl.SetLabels(ctx, scope, target, runnerID, labels)
	})
}

// DeleteRemoteRunner removes a runner on GitHub, e.g. when its computer is gone.
func (c *Console) DeleteRemoteRunner(ctx context.Context, accountID, scope, target, runnerID string) error {
	_, err := remote(ctx, accountID, func(ctx context.Context, cl *githubapi.Client) (struct{}, error) {
		return struct{}{}, cl.DeleteRunner(ctx, scope, target, runnerID)
	})
	return err
}

func (c *Console) RunnerJobs(ctx context.Context, accountID, repository, runner string) ([]githubapi.Job, error) {
	return remote(ctx, accountID, func(ctx context.Context, cl *githubapi.Client) ([]githubapi.Job, error) {
		return cl.RunnerJobs(ctx, repository, runner, 10)
	})
}

func (c *Console) SetRunnerGroup(ctx context.Context, accountID, scope, target string, groupID, runnerID int64, member bool) error {
	_, err := remote(ctx, accountID, func(ctx context.Context, cl *githubapi.Client) (struct{}, error) {
		return struct{}{}, cl.SetGroupMembership(ctx, scope, target, groupID, runnerID, member)
	})
	return err
}
