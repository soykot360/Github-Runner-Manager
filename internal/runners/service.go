package runners

import (
	"context"
	"errors"
	"fmt"
	"net/url"
	"os/user"
	"path/filepath"
	"runtime"
	"strconv"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

// TokenSource returns a short-lived GitHub runner token. It is called only
// after every local check passed, right before the helper needs the token.
type TokenSource func(ctx context.Context) (string, error)

// StaticToken wraps a token the user pasted from GitHub's settings page.
func StaticToken(token string) TokenSource {
	return func(context.Context) (string, error) {
		if token == "" {
			return "", errors.New("paste the token from the runner settings page on GitHub")
		}
		return token, nil
	}
}

// AccountToken asks GitHub for a registration or removal token with a saved
// account. The client must belong to the target's host.
func AccountToken(c *githubapi.Client, t Target, removal bool) TokenSource {
	return func(ctx context.Context) (string, error) {
		get := c.RegistrationToken
		if removal {
			get = c.RemovalToken
		}
		tok, err := get(ctx, t.Scope, t.Name)
		if err != nil {
			return "", fmt.Errorf("GitHub refused a runner token (%s needed): %w", githubapi.RequiredPermission(t.Scope), err)
		}
		return tok.Value(), nil
	}
}

// Plan is what a dry run reports: the review, without any change or token.
type Plan struct {
	Review       []ReviewItem `json:"review"`
	Dependencies []string     `json:"dependencies"`
	Docker       DockerInfo   `json:"docker"`
	Supported    bool         `json:"supported"`
	Reason       string       `json:"reason,omitempty"`
}

// Preview validates a request and describes every change setup would make.
// It runs unprivileged, requests no token and changes nothing.
func Preview(req Request, credential string) (Plan, error) {
	if err := req.Validate(); err != nil {
		return Plan{}, err
	}
	h := NativeHost()
	plan := Plan{Supported: runtime.GOOS == "linux" || runtime.GOOS == "darwin"}
	if !plan.Supported {
		plan.Reason = errHostUnsupported.Error()
		return plan, nil
	}
	if rec, err := LoadRecord(req.Name); err == nil && !sameRequest(rec.Request, req) {
		return plan, fmt.Errorf("a runner named %s already exists with different settings", req.Name)
	}
	me, _ := user.Current()
	if req.Workspace != "" {
		if _, err := GrantProblem(filepath.Dir(req.Workspace), me); err != nil {
			return plan, fmt.Errorf("workspace folder: %w", err)
		}
	}
	for _, f := range req.Folders {
		if _, err := GrantProblem(f.Path, me); err != nil {
			return plan, err
		}
	}
	var err error
	if plan.Dependencies, err = h.MissingDependencies(); err != nil {
		return plan, err
	}
	if plan.Dependencies == nil {
		plan.Dependencies = []string{}
	}
	plan.Docker, _ = h.Docker()
	if req.Docker && !plan.Docker.Supported {
		return plan, errors.New(plan.Docker.Reason)
	}
	if acct, exists, err := h.LookupUser(req.User); err == nil && exists && !req.CreateUser && acct.Admin {
		return plan, fmt.Errorf("%s is an administrator; runners must use a non-admin account", req.User)
	} else if err == nil && exists && req.CreateUser {
		if rec, err := LoadRecord(req.Name); err != nil || !rec.UserCreated {
			return plan, fmt.Errorf("user %s already exists; choose it as an existing user or pick another name", req.User)
		}
	}
	plan.Review = req.Review(runtime.GOOS, credential, plan.Dependencies)
	return plan, nil
}

// Add runs or resumes setup through the privileged helper. The token is
// fetched only when registration is still pending.
func Add(ctx context.Context, req Request, token TokenSource, progress Progress) (*Record, error) {
	if _, err := Preview(req, ""); err != nil {
		return nil, err
	}
	secret := ""
	if rec, err := LoadRecord(req.Name); err != nil || !rec.Registered {
		var err error
		if secret, err = token(ctx); err != nil {
			return nil, err
		}
	}
	res, err := Call(ctx, HelperRequest{Op: "install", Request: &req, Token: secret}, progress)
	return result(res, err)
}

// Uninstall removes a runner from this computer; with opts.Unregister it
// also removes it from GitHub, fetching a removal token only then.
func Uninstall(ctx context.Context, name string, opts RemoveOptions, token TokenSource, progress Progress) (*Record, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	if opts.Unregister && rec.Registered {
		if token == nil {
			return nil, errors.New("unregistering needs a removal token or a connected account")
		}
		if opts.Token, err = token(ctx); err != nil {
			return nil, err
		}
	}
	res, err := Call(ctx, HelperRequest{Op: "remove", Name: name, Remove: &opts}, progress)
	return result(res, err)
}

// RepairRunner reapplies a registered runner's service, access and checks.
func RepairRunner(ctx context.Context, name string, progress Progress) (*Record, error) {
	return result(Call(ctx, HelperRequest{Op: "repair", Name: name}, progress))
}

// ControlRunner starts, stops, restarts, enables or disables a runner.
func ControlRunner(ctx context.Context, name, action string, force bool) error {
	_, err := result(Call(ctx, HelperRequest{Op: "control", Name: name, Action: action, Force: force}, nil))
	return err
}

// RunnerLogs returns redacted service and runner diagnostics.
func RunnerLogs(ctx context.Context, name string, lines int) (string, error) {
	res, err := Call(ctx, HelperRequest{Op: "logs", Name: name, Lines: lines}, nil)
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	return res.Text, err
}

// InstallDependencies installs missing runner libraries from the system's
// package sources.
func InstallDependencies(ctx context.Context) (string, error) {
	res, err := Call(ctx, HelperRequest{Op: "deps"}, nil)
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	return res.Text, err
}

func result(res HelperResult, err error) (*Record, error) {
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	return res.Record, err
}

// Status is one row of the local runner inventory. Service and GitHub states
// are separate: a runner can run locally while GitHub shows it offline.
type Status struct {
	Record  *Record           `json:"record"`
	Service ServiceState      `json:"service"`
	GitHub  *githubapi.Runner `json:"github,omitempty"`
	Problem string            `json:"problem,omitempty"`
}

// Inventory lists runners this manager installed, with local service state.
// It needs no privileges and no GitHub access.
func Inventory() ([]Status, error) {
	records, err := List()
	if err != nil {
		return nil, err
	}
	h := NativeHost()
	out := make([]Status, 0, len(records))
	for _, rec := range records {
		st := Status{Record: rec}
		var err error
		if st.Service, err = h.ServiceState(ServiceName(rec.Request.Name)); err != nil {
			st.Problem = err.Error()
		}
		if acct, ok, _ := h.LookupUser(rec.Request.User); ok {
			st.Service.Busy = h.Busy(acct)
		}
		if !rec.Complete() {
			st.Problem = "Setup did not finish. Retry or remove it"
		}
		out = append(out, st)
	}
	return out, nil
}

// FindRemote looks up a runner by name at its GitHub target.
func FindRemote(ctx context.Context, c *githubapi.Client, t Target, name string) (*githubapi.Runner, error) {
	endpoint, err := githubapi.RunnerEndpoint(t.Scope, t.Name)
	if err != nil {
		return nil, err
	}
	var found struct {
		Runners []githubapi.Runner `json:"runners"`
	}
	if err := c.Get(ctx, endpoint+"?per_page=100&name="+url.QueryEscape(name), &found); err != nil {
		return nil, err
	}
	for i := range found.Runners {
		if found.Runners[i].Name == name {
			return &found.Runners[i], nil
		}
	}
	return nil, errors.New("GitHub has no runner named " + name + " at " + t.URL())
}

// RemoteID formats a GitHub runner ID for the githubapi calls.
func RemoteID(r *githubapi.Runner) string { return strconv.FormatInt(r.ID, 10) }
