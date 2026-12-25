package runners

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"net/url"
	"os/user"
	"path/filepath"
	"reflect"
	"runtime"
	"slices"
	"strconv"
	"strings"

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
		var access *githubapi.AccessError
		if errors.As(err, &access) && access.HTTP >= 500 {
			return "", fmt.Errorf("GitHub could not issue a runner token just now; run the command again: %w", err)
		}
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
	plan := Plan{Supported: true}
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
	if plan.Dependencies, err = h.MissingDependencies(&req); err != nil {
		return plan, err
	}
	if plan.Dependencies == nil {
		plan.Dependencies = []string{}
	}
	plan.Docker, _ = h.Docker()
	switch {
	case req.Docker && req.DockerRootful && !plan.Docker.Supported:
		return plan, errors.New(plan.Docker.Reason)
	case req.Docker && !req.DockerRootful && !plan.Docker.Rootless && !contains(plan.Dependencies, "docker-ce-rootless-extras"):
		return plan, errors.New(firstSet(plan.Docker.RootlessReason, "rootless Docker is not available on this computer"))
	case req.Outbound == OutboundWeb && runtime.GOOS == "darwin":
		return plan, errors.New("limiting outbound traffic per runner user is available on Linux and Windows only")
	}
	if acct, exists, err := h.LookupUser(req.User); err == nil && exists && !req.CreateUser && acct.Admin {
		return plan, fmt.Errorf("%s is an administrator; runners must use a non-admin account", req.User)
	} else if err == nil && exists && !req.CreateUser && (req.IsRestricted() || h.OS() == "windows") { // Windows: the manager must own the password
		if problems := h.UserProblems(context.Background(), acct); len(problems) > 0 {
			return plan, fmt.Errorf("%s cannot be a restricted runner user: %s. Nothing was changed; create a dedicated user instead", req.User, strings.Join(problems, "; "))
		}
	} else if err == nil && exists && req.CreateUser {
		if rec, err := LoadRecord(req.Name); err != nil || !rec.UserCreated {
			return plan, fmt.Errorf("user %s already exists; choose it as an existing user or pick another name", req.User)
		}
	}
	plan.Review = req.Review(runtime.GOOS, credential, plan.Dependencies)
	if req.JIT {
		plan.Review = append(plan.Review, ReviewItem{Title: "Just in time", Detail: "Nothing is registered now and the service stays stopped. ghrunner runner jit " + req.Name + " registers a single-use runner for each job, starts the service for it and removes the registration after the job"})
	}
	if req.Adopt != "" {
		plan.Review = append(plan.Review, ReviewItem{Title: "Adopt", Detail: "No new registration and no token. Stops and removes the service set up for " + req.Adopt + ", moves its registration (.runner, .credentials) into the managed runner and deletes the old copies. Labels, group and history on GitHub stay",
			Risk: "A job running from the old folder is cancelled"})
	}
	shared, err := peers(&Record{Request: req})
	if err != nil {
		return plan, err
	}
	if len(shared) > 0 {
		plan.Review = append(plan.Review, ReviewItem{Title: "Shared user", Detail: req.User + " already runs " + names(shared) + ". All of them share its folder access, Docker access and login and outbound policies",
			Risk: "A job on any of these runners can read and change the others' files"})
	}
	return plan, nil
}

// Add runs or resumes setup through the privileged helper. The token is
// fetched only when registration is still pending.
func Add(ctx context.Context, req Request, token TokenSource, progress Progress) (*Record, error) {
	if _, err := Preview(req, ""); err != nil {
		return nil, err
	}
	secret := ""
	if rec, err := LoadRecord(req.Name); req.Adopt == "" && !req.JIT && (err != nil || !rec.HasRegistration()) {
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
	if err != nil && (!opts.Force || errors.Is(err, fs.ErrNotExist)) {
		return nil, err
	}
	if err == nil && opts.Unregister && rec.Registered {
		if err := rec.Request.Target.Supported(); err != nil {
			return nil, fmt.Errorf("%w; remove it from this computer without unregistering, then delete it on that host's runner settings page", err)
		}
		if token == nil {
			return nil, errors.New("unregistering needs a removal token or a connected account")
		}
		if opts.Token, err = token(ctx); err != nil {
			if !opts.Force || ctx.Err() != nil {
				return nil, err
			}
			note(progress, "remove: unregister", "No removal token: "+err.Error())
		}
	}
	res, err := Call(ctx, HelperRequest{Op: "remove", Name: name, Remove: &opts}, progress)
	return result(res, err)
}

// RepairRunner reapplies a registered runner's service, access and checks.
func RepairRunner(ctx context.Context, name string, force bool, progress Progress) (*Record, error) {
	return result(Call(ctx, HelperRequest{Op: "repair", Name: name, Force: force}, progress))
}

// UpdateRunnerVersion installs an official runner version ("" = the pinned one).
func UpdateRunnerVersion(ctx context.Context, name, version string, force bool, progress Progress) (*Record, error) {
	return result(Call(ctx, HelperRequest{Op: "update", Name: name, Runner: version, Force: force}, progress))
}

// RollbackRunnerVersion goes back to the version an update replaced.
func RollbackRunnerVersion(ctx context.Context, name string, force bool, progress Progress) (*Record, error) {
	return result(Call(ctx, HelperRequest{Op: "rollback", Name: name, Force: force}, progress))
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

// Privileged reports whether this process already runs as root or as an
// elevated administrator.
func Privileged() bool { return privileged() }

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
	records, damaged, err := listAll()
	if err != nil {
		return nil, err
	}
	h := NativeHost()
	out := make([]Status, 0, len(records)+len(damaged))
	for _, d := range damaged { // shown, so the owner sees why shared changes are refused
		out = append(out, Status{Record: &Record{Request: Request{Name: d.Name}}, Problem: damagedError([]DamagedJournal{d}).Error()})
	}
	for _, rec := range records {
		st := Status{Record: rec}
		var err error
		if st.Service, err = h.ServiceState(ServiceName(rec.Request.Name)); err != nil {
			st.Problem = err.Error()
		}
		if acct, ok, _ := h.LookupUser(rec.Request.User); ok {
			var err error
			if st.Service.Busy, err = h.Busy(rec, acct); err != nil {
				st.Problem = "Could not tell whether a job is running"
			}
		}
		if !rec.Complete() {
			st.Problem = "Setup did not finish. Retry or remove it"
		}
		if rec.removal() == removalDone {
			st.Problem = "Removed; kept its " + strings.Join(rec.keptBySetup(), " and ") + ". Remove it again to delete that or to clear this entry, or set it up again"
		}
		if err := rec.Request.Target.Supported(); err != nil {
			st.Problem = strings.TrimSpace(st.Problem + " " + err.Error())
		}
		out = append(out, st)
	}
	return out, nil
}

// DeleteLeftOver deletes on GitHub a runner that a forced removal could not
// unregister. rec is what the removal returned.
func DeleteLeftOver(ctx context.Context, c *githubapi.Client, rec *Record) error {
	t := rec.Request.Target
	found, err := FindRemote(ctx, c, t, rec.Request.Name)
	if err == nil {
		err = rec.isRemote(found)
	}
	if err == nil {
		err = c.DeleteRunner(ctx, t.Scope, t.Name, strconv.FormatInt(found.ID, 10))
	}
	if err != nil {
		return err
	}
	rec.Registered = false
	rec.Left = slices.DeleteFunc(rec.Left, func(s string) bool { return strings.HasPrefix(s, "unregister: ") })
	return nil
}

// isRemote tells whether found is this runner and not one of another computer
// that has taken over the name since.
func (r *Record) isRemote(found *githubapi.Runner) error {
	if r.RemoteID == 0 || found.ID != r.RemoteID {
		return errors.New("the runner called " + r.Request.Name + " there could not be confirmed as this one; delete it on GitHub if it is")
	}
	return nil
}

// FindRemote looks up a runner by name at its GitHub target.
func FindRemote(ctx context.Context, c *githubapi.Client, t Target, name string) (*githubapi.Runner, error) {
	if err := t.Supported(); err != nil {
		return nil, err
	}
	endpoint, err := githubapi.RunnerEndpoint(t.Scope, t.Name)
	if err != nil {
		return nil, err
	}
	var found struct {
		Runners []githubapi.Runner `json:"runners"`
	}
	if err := c.Get(ctx, endpoint+"?per_page=100&name="+url.QueryEscape(name), &found); err != nil {
		var access *githubapi.AccessError
		if errors.As(err, &access) && (access.Status == "missing_or_hidden" || access.Status == "missing_permission") {
			return nil, fmt.Errorf("this account can't read the runners of %s; choose one with access to it: %w", t.Name, err)
		}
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

// jobState describes whether a disruptive action would interrupt a job.
func jobState(h Host, rec *Record) ReviewItem {
	acct, ok, err := h.LookupUser(rec.Request.User)
	if err != nil || !ok {
		return ReviewItem{Title: "Running job", Detail: "The runner user is missing, so no job can be running"}
	}
	switch busy, err := h.Busy(rec, acct); {
	case err != nil:
		return ReviewItem{Title: "Running job", Detail: "Unknown: " + err.Error(), Risk: "If a job is running it will be cancelled; applying needs --force"}
	case busy:
		return ReviewItem{Title: "Running job", Detail: "A job is running now", Risk: "Applying cancels the job unless you wait; applying now needs --force"}
	}
	return ReviewItem{Title: "Running job", Detail: "None"}
}

// PlanRemoval lists what Remove would change, without changing anything.
func PlanRemoval(name string, opts RemoveOptions) ([]ReviewItem, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		if opts.Force && !errors.Is(err, fs.ErrNotExist) {
			return []ReviewItem{
				{Title: "Service", Detail: "Stop and uninstall " + ServiceName(name), Risk: "A running job is cancelled"},
				{Title: "Runner files", Detail: "Delete " + InstallDir(name)},
				{Title: "Everything else", Detail: "Its record is damaged, so its user, work folder, folder access and GitHub registration are unknown and stay"},
			}, nil
		}
		return nil, err
	}
	h := NativeHost()
	others, err := peers(rec)
	if err != nil && !opts.Force {
		return nil, err
	}
	items := []ReviewItem{jobState(h, rec), {Title: "Service", Detail: "Stop and uninstall " + ServiceName(name)}}
	if rec.removal() == removalDone {
		items = append(items, ReviewItem{Title: "Already removed", Detail: "This clears its entry here. What you keep now is yours to delete later"})
	}
	if opts.Force {
		items = append(items, ReviewItem{Title: "Forced", Detail: "Goes on when a step fails, lists what it could not undo and stops managing the runner", Risk: "A running job is cancelled"})
	}
	switch {
	case !rec.Registered:
		items = append(items, ReviewItem{Title: "GitHub", Detail: "Not registered"})
	case opts.Unregister:
		items = append(items, ReviewItem{Title: "GitHub", Detail: "Unregister from " + rec.Request.Target.URL() + " with a fresh removal token (requested only when applying)"})
	default:
		items = append(items, ReviewItem{Title: "GitHub", Detail: "Stays registered; it shows offline until you delete it there"})
	}
	docker := "No Docker access was added"
	switch {
	case (rec.DockerAdded || rec.Rootless != nil) && len(others) > 0:
		docker = "Keep it: other runners of this user use it (" + names(others) + ")"
	case rec.Rootless != nil:
		docker = "Stop and delete rootless Docker for " + rec.Request.User + ", including its images"
	case rec.DockerAdded:
		docker = "Remove " + rec.Request.User + " from the docker group"
	}
	items = append(items, ReviewItem{Title: "Docker", Detail: docker})
	var restored, kept []string
	for _, g := range rec.Grants {
		for _, p := range append(append([]string{}, g.Traverse...), g.Path) {
			if p == g.Path && g.Access == "workspace" {
				continue
			}
			if neededByPeers(others, p) {
				kept = append(kept, p)
			} else {
				restored = append(restored, p)
			}
		}
	}
	var parts []string
	if len(restored) > 0 {
		parts = append(parts, "Restore the original permissions of "+strings.Join(restored, ", "))
	}
	if len(kept) > 0 {
		parts = append(parts, "keep the access other runners of this user need on "+strings.Join(kept, ", ")+" ("+names(others)+")")
	}
	access := strings.Join(parts, "; ")
	if access == "" {
		access = "No folder access was added"
	}
	items = append(items, ReviewItem{Title: "Folder access", Detail: access}, ReviewItem{Title: "Runner files", Detail: "Delete " + InstallDir(name)})
	ws := firstSet(rec.Workspace, rec.Request.WorkspaceFor())
	switch {
	case !opts.DeleteWorkspace:
		items = append(items, ReviewItem{Title: "Workspace", Detail: "Keep " + ws})
	case !rec.WorkspaceCreated && gone(ws):
		items = append(items, ReviewItem{Title: "Workspace", Detail: ws + " was already deleted"})
	case !rec.WorkspaceCreated:
		items = append(items, ReviewItem{Title: "Workspace", Detail: "Keep " + ws + ": it existed before setup"})
	default:
		items = append(items, ReviewItem{Title: "Workspace", Detail: "Delete " + ws, Risk: "Files in it are deleted"})
	}
	user := "Keep " + rec.Request.User
	switch {
	case len(others) > 0:
		user += ": other runners use it (" + names(others) + ")"
	case opts.DeleteUser && rec.UserCreated:
		user = "Delete " + rec.Request.User + " and its home folder"
	case opts.DeleteUser:
		user += ": it existed before setup"
	}
	items = append(items, ReviewItem{Title: "User", Detail: user})
	if len(others) == 0 && rec.Request.IsRestricted() {
		items = append(items, ReviewItem{Title: "Login and outbound policies", Detail: "Remove " + rec.Request.User + " from the SSH denial and outbound limits; the policies go away with the last runner that needs them"})
	}
	return items, nil
}

// PlanRepair lists what Repair would reapply.
func PlanRepair(name string) ([]ReviewItem, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	return []ReviewItem{jobState(NativeHost(), rec),
		{Title: "Reapply", Detail: "User checks, folders, folder access, Docker access, login and outbound policies, then reinstall and restart " + ServiceName(name) + " and check everything as " + rec.Request.User}}, nil
}

// PlanControl describes a service action before it runs.
func PlanControl(name, action string) ([]ReviewItem, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	what := map[string]string{"start": "Start the service now; start-at-boot stays as it is", "stop": "Stop the service now; start-at-boot stays as it is",
		"restart": "Stop and start the service", "enable": "Start at boot; the service keeps its current running state", "disable": "Do not start at boot; the service keeps running until stopped"}[action]
	if what == "" {
		return nil, errors.New("action must be start, stop, restart, enable or disable")
	}
	items := []ReviewItem{{Title: "Action", Detail: what}}
	if action == "stop" || action == "restart" {
		items = append([]ReviewItem{jobState(NativeHost(), rec)}, items...)
	}
	return items, nil
}

// ReconfigureRunner changes labels and group on GitHub, then the host settings
// through the helper. Settings that need a new registration are refused first.
func ReconfigureRunner(ctx context.Context, c *githubapi.Client, want Request, force bool, progress Progress) (*Record, error) {
	rec, err := CheckReconfigure(want)
	if err != nil {
		return nil, err
	}
	if err := ReconfigureOnGitHub(ctx, c, rec, want); err != nil {
		return nil, err
	}
	return ReconfigureHost(ctx, want, force, progress)
}

// CheckReconfigure returns the runner's current record when want changes only
// what can change in place. It changes nothing.
func CheckReconfigure(want Request) (*Record, error) {
	rec, err := LoadRecord(want.Name)
	if err != nil {
		return nil, err
	}
	if !reflect.DeepEqual(withMutable(want, rec.Request), rec.Request) {
		return nil, errors.New("only shared folders, Docker, start at boot, the outbound limit, labels, group, variables and limits change in place; to change the user, workspace, profile or registration settings, clone the runner or set it up again")
	}
	return rec, errors.Join(want.Validate(), rec.Request.Target.Supported())
}

// ChangesGitHub reports whether want changes labels or the group, which need
// an account.
func ChangesGitHub(rec *Record, want Request) bool {
	return !slices.Equal(want.Labels, rec.Request.Labels) || want.Group != rec.Request.Group
}

// ReconfigureOnGitHub changes the runner's labels and group on GitHub.
func ReconfigureOnGitHub(ctx context.Context, c *githubapi.Client, rec *Record, want Request) error {
	if !ChangesGitHub(rec, want) {
		return nil
	}
	t := rec.Request.Target
	remote, err := FindRemote(ctx, c, t, want.Name)
	if err != nil {
		return err
	}
	if !slices.Equal(want.Labels, rec.Request.Labels) {
		if _, err := c.SetLabels(ctx, t.Scope, t.Name, RemoteID(remote), want.Labels); err != nil {
			return fmt.Errorf("changing labels on GitHub: %w", err)
		}
	}
	if want.Group != rec.Request.Group {
		return moveToGroup(ctx, c, t, want.Group, remote.ID)
	}
	return nil
}

// ReconfigureHost applies want on this computer through the helper.
func ReconfigureHost(ctx context.Context, want Request, force bool, progress Progress) (*Record, error) {
	return result(Call(ctx, HelperRequest{Op: "reconfigure", Request: &want, Force: force}, progress))
}

func moveToGroup(ctx context.Context, c *githubapi.Client, t Target, group string, runnerID int64) error {
	if t.Scope == "repo" {
		return errors.New("runner groups belong to organizations")
	}
	groups, err := c.RunnerGroups(ctx, t.Scope, t.Name)
	if err != nil {
		return err
	}
	for _, g := range groups {
		if g.Name == group || (group == "" && g.Name == "Default") {
			return c.SetGroupMembership(ctx, t.Scope, t.Name, g.ID, runnerID, true)
		}
	}
	return fmt.Errorf("%s has no runner group named %q", t.URL(), group)
}

// SuperviseJIT runs a JIT runner for jobs jobs (0: until cancelled). The
// account token goes to the helper over its private connection and stays in
// its memory; an App installation token lasts an hour.
func SuperviseJIT(ctx context.Context, name string, token TokenSource, jobs int, force bool, progress Progress) (*Record, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	if !rec.Request.JIT {
		return nil, errors.New(name + " is not a JIT runner")
	}
	secret, err := token(ctx)
	if err != nil {
		return nil, err
	}
	return result(Call(ctx, HelperRequest{Op: "jit", Name: name, Token: secret, Lines: jobs, Force: force}, progress))
}

// ChangeToolchain asks the helper to change toolchains; without runners it
// acts on every managed runner and needs administrator rights.
func ChangeToolchain(ctx context.Context, req ToolRequest, progress Progress) (ToolState, error) {
	op := "toolchain"
	if len(req.Runners) == 0 {
		op = "toolchain-all"
	}
	res, err := Call(ctx, HelperRequest{Op: op, Tool: &req}, progress)
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	var st ToolState
	if res.Text != "" {
		_ = json.Unmarshal([]byte(res.Text), &st)
	}
	return st, err
}

// Batch runs several helper operations under one authorization.
func Batch(ctx context.Context, reqs []HelperRequest, progress Progress) ([]HelperResult, error) {
	res, err := Call(ctx, HelperRequest{Op: "batch", Batch: reqs}, progress)
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	return res.Results, err
}

// BulkRequests builds one helper operation per runner for a bulk action:
// start, stop, restart, enable, disable, repair, update, clean or remove.
func BulkRequests(action string, names []string, force bool, version string, remove RemoveOptions) ([]HelperRequest, error) {
	var reqs []HelperRequest
	for _, n := range names {
		switch action {
		case "start", "stop", "restart", "enable", "disable":
			reqs = append(reqs, HelperRequest{Op: "control", Name: n, Action: action, Force: force})
		case "repair":
			reqs = append(reqs, HelperRequest{Op: "repair", Name: n, Force: force})
		case "update":
			reqs = append(reqs, HelperRequest{Op: "update", Name: n, Runner: version, Force: force})
		case "clean":
			reqs = append(reqs, HelperRequest{Op: "clean", Name: n, Force: force})
		case "remove":
			opts := remove // each gets a token of its own
			reqs = append(reqs, HelperRequest{Op: "remove", Name: n, Remove: &opts})
		default:
			return nil, errors.New("the action is start, stop, restart, enable, disable, repair, update, clean or remove")
		}
	}
	return reqs, nil
}
