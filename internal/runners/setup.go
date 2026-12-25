package runners

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/user"
	"path/filepath"
	"regexp"
	"runtime"
	"strings"

	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

// Progress receives step updates for the progress view.
type Progress func(Step)

// Install applies a setup, or resumes one that failed or was interrupted. A
// retry must repeat the recorded request. token is the registration token; it
// is only needed until registration succeeds and is never stored.
func Install(ctx context.Context, h Host, req Request, token string, owner int, progress Progress) (*Record, error) {
	if err := errors.Join(req.Validate(), req.Target.Supported(), limitsSupported(h.OS(), &req)); err != nil {
		return nil, err
	}
	unlock, err := lockRunner(req.Name)
	if err != nil {
		return nil, err
	}
	defer unlock()
	unlockHost, err := lockHost(ctx)
	if err != nil {
		return nil, err
	}
	defer unlockHost()
	replace := req.Replace
	req.Replace = false
	if err := settleRename(req.Name); err != nil {
		return nil, err
	}
	rec, err := LoadRecord(req.Name)
	switch {
	case errors.Is(err, fs.ErrNotExist):
		rec = &Record{Request: req, Owner: owner, OwnerSID: ownerSID(owner)}
	case err != nil:
		return nil, err
	case owner != 0 && rec.Owner != owner:
		return nil, fmt.Errorf("runner %s belongs to another user of this computer", req.Name)
	case !sameRequest(rec.Request, req):
		return nil, fmt.Errorf("a runner named %s already exists with different settings; remove it or choose another name", req.Name)
	}
	switch rec.removal() {
	case removalUnfinished:
		return nil, fmt.Errorf("removing %s did not finish; run remove again before setting it up", req.Name)
	case removalDone:
		rec.Steps, rec.Left = nil, nil // the old steps describe a runner that is gone: set it up again from the start
		if rec.Registered {            // kept on GitHub, but its credentials here are deleted
			rec.Registered, rec.Replace = false, true
		}
	}
	if _, err := peers(rec); err != nil { // a shared user's needs must be known before anything changes
		return nil, err
	}
	rec.Replace = rec.Replace || replace
	useProxy(&rec.Request)
	if rec.Registered {
		if err := guardJob(h, rec, false, "finishing setup reinstalls its service"); err != nil {
			return nil, err
		}
	}
	return rec, finish(rec, run(ctx, rec, installSteps, progress, func(name string) (string, error) {
		return installStep(ctx, h, rec, name, token)
	}))
}

func finish(rec *Record, err error) error {
	if err != nil {
		return err
	}
	rec.Installed = true
	return rec.save()
}

// Repair reapplies the service, folder access, Docker access and checks of a
// registered runner. It needs no GitHub credential.
func Repair(ctx context.Context, h Host, name string, owner int, force bool, progress Progress) (*Record, error) {
	unlock, err := lockRunner(name)
	if err != nil {
		return nil, err
	}
	defer unlock()
	unlockHost, err := lockHost(ctx)
	if err != nil {
		return nil, err
	}
	defer unlockHost()
	rec, err := LoadRecord(name)
	switch {
	case err != nil:
		return nil, err
	case owner != 0 && rec.Owner != owner:
		return nil, fmt.Errorf("runner %s belongs to another user of this computer", name)
	case !rec.managed():
		return nil, errors.New("this runner never finished registering; retry setup with a fresh registration token")
	}
	if acct, ok, err := h.LookupUser(rec.Request.User); err != nil || (ok && (acct.UID == 0 || acct.Admin)) {
		return nil, errors.Join(err, fmt.Errorf("%s is an administrator; runners must use a non-admin user", rec.Request.User))
	}
	if err := guardJob(h, rec, force, "repair reinstalls its service"); err != nil {
		return nil, err
	}
	for _, s := range []string{StepUser, StepDirectories, StepFolders, StepDocker, StepIsolation, StepService, StepVerify} {
		if st := rec.step(s); st.Status != Skipped {
			st.Status = Pending
		}
	}
	return rec, finish(rec, run(ctx, rec, installSteps, progress, func(step string) (string, error) {
		return installStep(ctx, h, rec, step, "")
	}))
}

func run(ctx context.Context, rec *Record, steps []string, progress Progress, apply func(string) (string, error)) error {
	if progress == nil {
		progress = func(Step) {}
	}
	for _, name := range steps {
		s := rec.step(name)
		if s.Status == Done || s.Status == Skipped {
			progress(*s)
			continue
		}
		if ctx.Err() != nil {
			s.Status, s.Detail = Cancelled, "Stopped before this step. Retry to continue"
			progress(*s)
			return errors.Join(ctx.Err(), rec.save())
		}
		s.Status, s.Detail = Running, ""
		progress(*s)
		detail, err := apply(name)
		switch {
		case errors.Is(err, errSkip):
			s.Status, s.Detail = Skipped, detail
		case err != nil && ctx.Err() != nil:
			s.Status, s.Detail = Cancelled, "Interrupted. Retry to continue"
		case err != nil:
			s.Status, s.Detail = Failed, err.Error()
		default:
			s.Status, s.Detail = Done, detail
		}
		progress(*s)
		saveErr := rec.save()
		if err != nil && !errors.Is(err, errSkip) && !(rec.forced && ctx.Err() == nil) {
			return errors.Join(fmt.Errorf("%s: %w", name, err), saveErr)
		}
		if saveErr != nil {
			return saveErr
		}
	}
	return nil
}

var errSkip = errors.New("skipped")

// guardJob refuses a disruptive action while the runner may be running a job,
// unless the user explicitly chose to go ahead. Unknown counts as busy.
func guardJob(h Host, rec *Record, force bool, why string) error {
	if force {
		return nil
	}
	acct, ok, err := h.LookupUser(rec.Request.User)
	if err != nil || !ok {
		return err
	}
	switch busy, err := h.Busy(rec, acct); {
	case err != nil:
		return fmt.Errorf("could not tell whether %s is running a job (%v); %s, which would cancel a running job. Retry, or force it", rec.Request.Name, err, why)
	case busy:
		return jobRunning(fmt.Sprintf("%s is running a job and %s, which would cancel it; wait for the job to finish, or force it", rec.Request.Name, why))
	}
	return nil
}

type jobRunning string

func (e jobRunning) Error() string { return string(e) }
func (jobRunning) Unwrap() error   { return errJobRunning }

func sameRequest(a, b Request) bool {
	a.Replace, b.Replace = false, false // a choice for one attempt, not a setting
	x, _ := json.Marshal(a)
	y, _ := json.Marshal(b)
	return string(x) == string(y)
}

func installStep(ctx context.Context, h Host, rec *Record, step, token string) (string, error) {
	req := &rec.Request
	acct, exists, err := h.LookupUser(req.User)
	if err != nil {
		return "", err
	}
	if step != StepUser && !exists {
		return "", fmt.Errorf("user %s no longer exists; remove the runner and set it up again", req.User)
	}
	switch step {
	case StepUser:
		return prepareUser(h, rec, acct, exists)
	case StepDirectories:
		return prepareDirectories(h, rec, acct)
	case StepPackage:
		if _, err := os.Stat(filepath.Join(InstallDir(req.Name), configScript)); err == nil {
			if info, err := os.Lstat(InstallDir(req.Name)); err == nil && !handedOver(info, acct) {
				return "Runner files already in place", handOverTree(InstallDir(req.Name), acct) // an earlier handover stopped partway
			}
			return "Runner files already in place", nil
		}
		asset, err := runnerpkg.ForPlatform(runtime.GOOS, runtime.GOARCH)
		if err != nil {
			return "", err
		}
		if err := h.Stage(ctx, InstallDir(req.Name), asset); err != nil {
			return "", err
		}
		rec.Version = runnerpkg.Version
		if sharePackages { // before the handover, while only root can reach the files
			if err := shareRunnerFiles(ctx, InstallDir(req.Name), runnerpkg.Version); err != nil {
				return "", err
			}
		}
		return "Verified official runner " + runnerpkg.Version, handOverTree(InstallDir(req.Name), acct)
	case StepDependencies:
		missing, err := h.MissingDependencies(req)
		if err != nil {
			return "", err
		}
		if len(missing) == 0 {
			return "All runtime libraries are present", errSkip
		}
		return "Installed " + strings.Join(missing, ", "), h.InstallDependencies(ctx, missing)
	case StepFolders:
		return applyGrants(ctx, h, rec, acct)
	case StepDocker:
		if !req.Docker {
			return "Docker access not requested", errSkip
		}
		if !req.DockerRootful {
			done, err := h.EnableRootless(ctx, acct)
			rec.Rootless = mergeRootless(rec.Rootless, done)
			return "Rootless Docker running as " + acct.Name, err
		}
		info, err := h.Docker()
		if err != nil {
			return "", err
		}
		if !info.Supported {
			return "", errors.New(info.Reason)
		}
		changed, err := h.DockerGroup(acct, true)
		rec.DockerAdded = rec.DockerAdded || changed
		return info.Grant, err
	case StepIsolation:
		return applyIsolation(ctx, h, rec)
	case StepRegister:
		if rec.Registered {
			return "Already registered", nil
		}
		if req.Adopt != "" {
			return adoptRegistration(h, rec, acct)
		}
		if req.JIT {
			return "Registers for each job just in time (ghrunner runner jit)", errSkip
		}
		if token == "" {
			return "", errors.New("a registration token is needed to finish; get a fresh one from GitHub and retry")
		}
		if err := writeEnv(rec, acct); err != nil { // before config.sh, which may need the proxy
			return "", fmt.Errorf("set the runner's variables: %w", err)
		}
		args := configArgs(req)
		if rec.Replace {
			args = append(args, "--replace")
		}
		out, err := h.RunAs(ctx, acct, InstallDir(req.Name), []string{"ACTIONS_RUNNER_INPUT_TOKEN=" + token}, configCommand, args...)
		if err != nil {
			return "", fmt.Errorf("GitHub registration failed: %s", tail(Redact(out, token), 6))
		}
		rec.Registered, rec.Replace = true, false
		return "Registered with " + req.Target.URL(), nil
	case StepService:
		if err := writeEnv(rec, acct); err != nil {
			return "", fmt.Errorf("set the runner's variables: %w", err)
		}
		if err := h.InstallService(rec, acct); err != nil {
			return "", err
		}
		if req.JIT { // started by the supervisor once a job's registration is in place
			if err := h.ControlService(ServiceName(req.Name), "stop"); err != nil {
				return "", err
			}
			return ServiceName(req.Name) + " installed; started for each job", nil
		}
		return ServiceName(req.Name) + " started", nil
	case StepVerify:
		return verify(ctx, h, rec, acct)
	}
	return "", errors.New("unknown setup step")
}

func configArgs(req *Request) []string {
	args := []string{"--unattended", "--url", req.Target.URL(), "--name", req.Name, "--work", req.WorkspaceFor()}
	if len(req.Labels) > 0 {
		args = append(args, "--labels", strings.Join(req.Labels, ","))
	}
	if req.Group != "" {
		args = append(args, "--runnergroup", req.Group)
	}
	if req.Ephemeral {
		args = append(args, "--ephemeral")
	}
	if req.DisableUpdate {
		args = append(args, "--disableupdate")
	}
	return args
}

func prepareUser(h Host, rec *Record, acct Account, exists bool) (string, error) {
	req := &rec.Request
	owner := ownerUser(rec)
	switch {
	case req.CreateUser && exists && !rec.UserCreated:
		return "", fmt.Errorf("user %s already exists; choose it as an existing user or pick another name", req.User)
	case req.CreateUser && !exists:
		created, err := h.CreateUser(req.User, UserHome(req.User))
		if err != nil {
			return "", err
		}
		rec.UserCreated = true
		return fmt.Sprintf("Created %s (uid %d), home %s", created.Name, created.UID, created.Home), nil
	case !exists:
		return "", fmt.Errorf("user %s does not exist", req.User)
	case acct.UID == 0 || acct.Admin:
		return "", fmt.Errorf("%s is an administrator; runners must use a non-admin account", req.User)
	case owner != nil && sameUser(acct, owner):
		return "", errors.New("the runner cannot use your own account, because jobs could then read your GitHub credentials")
	}
	others, err := peers(rec)
	if err != nil {
		return "", err
	}
	for _, p := range others {
		if p.Request.IsRestricted() != req.IsRestricted() || p.Request.Outbound != req.Outbound || (p.Request.Docker && p.Request.DockerRootful) != (req.Docker && req.DockerRootful) {
			return "", fmt.Errorf("%s already runs %s with a different profile, outbound or Docker policy; runners that share a user share these, so use a separate user", acct.Name, p.Request.Name)
		}
	}
	if problems := h.UserProblems(context.Background(), acct); len(problems) > 0 && (req.IsRestricted() || h.OS() == "windows") {
		return "", fmt.Errorf("%s cannot run jobs: %s. Nothing about the account was changed; create a dedicated user instead", acct.Name, strings.Join(problems, "; "))
	}
	if shared := others; len(shared) > 0 {
		return fmt.Sprintf("Using %s, shared with %s: these runners share its permissions and Docker access", acct.Name, names(shared)), nil
	}
	return "Using " + acct.Name, nil
}

func prepareDirectories(h Host, rec *Record, acct Account) (string, error) {
	req := &rec.Request
	for _, d := range []string{Base, filepath.Join(Base, "runners"), filepath.Join(Base, "work"), filepath.Join(Base, "home")} {
		if err := os.MkdirAll(d, 0o755); err != nil {
			return "", err
		}
		if err := os.Chmod(d, 0o755); err != nil { // the runner must list every ancestor
			return "", err
		}
	}
	install := InstallDir(req.Name)
	if err := os.Mkdir(install, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return "", err
	}
	if err := giveTo(install, acct); err != nil {
		return "", err
	}
	ws := req.WorkspaceFor()
	resolvedParent, err := filepath.EvalSymlinks(filepath.Dir(ws))
	if err != nil {
		return "", fmt.Errorf("workspace parent folder: %w", err)
	}
	ws = filepath.Join(resolvedParent, filepath.Base(ws))
	if req.Workspace != "" {
		if err := checkPathSyntax(ws); err != nil {
			return "", fmt.Errorf("workspace resolves to %s: %w", ws, err)
		}
		if _, err := GrantProblem(resolvedParent, ownerUser(rec)); err != nil {
			return "", fmt.Errorf("workspace folder: %w", err)
		}
	}
	switch err := os.Mkdir(ws, 0o700); {
	case err == nil:
		rec.WorkspaceCreated = true
	case !errors.Is(err, fs.ErrExist):
		return "", err
	}
	if err := secureDir(ws, acct, rec.WorkspaceCreated); err != nil {
		return "", err
	}
	rec.Workspace = ws
	traverse, err := addTraverse(context.Background(), h, acct, filepath.Dir(ws))
	if err != nil {
		return "", err
	}
	if len(traverse) > 0 {
		rec.Grants = mergeGrant(rec.Grants, AppliedGrant{Path: ws, Access: "workspace", Traverse: traverse})
	}
	return fmt.Sprintf("Runner files %s, workspace %s", install, ws), nil
}

// GrantProblem explains why a folder cannot be granted. owner is the person
// running the manager; their credentials and other users' data stay private.
func GrantProblem(path string, owner *user.User) (string, error) {
	resolved, err := filepath.EvalSymlinks(path)
	if err != nil {
		return "", fmt.Errorf("%s: %w", path, err)
	}
	if err := checkPathSyntax(resolved); err != nil {
		return "", fmt.Errorf("%s resolves to %s: %w", path, resolved, err)
	}
	info, err := os.Stat(resolved)
	if err != nil {
		return "", err
	}
	if !info.IsDir() {
		return "", fmt.Errorf("%s is not a folder", resolved)
	}
	if !ownedByAdminOr(resolved, info, owner) {
		return "", fmt.Errorf("%s belongs to another user", resolved)
	}
	if m := homeFolders.FindStringSubmatch(resolved); m != nil && !sharedHome(m[2]) && (owner == nil || !within(owner.HomeDir, m[0])) {
		return "", fmt.Errorf("%s is inside another user's home folder", resolved)
	}
	if owner != nil && owner.HomeDir != "" {
		if samePath(resolved, owner.HomeDir) {
			return "", errors.New("grant a folder inside your home, not the whole home folder")
		}
		for _, private := range privateHomeFolders {
			p := filepath.Join(owner.HomeDir, private)
			if within(resolved, p) || within(p, resolved) {
				return "", fmt.Errorf("%s would expose %s, which holds credentials or this app's data", resolved, p)
			}
		}
	}
	return resolved, nil
}

func applyGrants(ctx context.Context, h Host, rec *Record, acct Account) (string, error) {
	if len(rec.Request.Folders) == 0 {
		return "No extra folders", errSkip
	}
	owner := ownerUser(rec)
	others, err := peers(rec)
	if err != nil {
		return "", err
	}
	var done []string
	for _, f := range rec.Request.Folders {
		resolved, err := GrantProblem(f.Path, owner)
		if err != nil {
			return "", err
		}
		rec.Grants = mergeGrant(rec.Grants, AppliedGrant{Path: resolved, Access: f.Access})
		if err := rec.save(); err != nil { // journaled before a partial change can happen
			return "", err
		}
		// The user's access is shared, so a weaker grant must not take away what
		// another runner of this user needs; each service's sandbox still limits
		// its own runner to what it asked for.
		access := f.Access
		for _, r := range others {
			for _, g := range r.Grants {
				if g.Path == resolved && g.Access != "workspace" && strength(g.Access) > strength(access) {
					access = g.Access
				}
			}
		}
		if err := grantPath(h, acct, resolved, access); err != nil {
			return "", err
		}
		traverse, err := addTraverse(ctx, h, acct, filepath.Dir(resolved))
		rec.Grants = mergeGrant(rec.Grants, AppliedGrant{Path: resolved, Access: f.Access, Traverse: traverse})
		if err != nil {
			return "", err
		}
		done = append(done, map[string]string{ReadOnly: "read only ", ReadWrite: "read and write "}[f.Access]+resolved)
	}
	return strings.Join(done, "; "), nil
}

// addTraverse gives the runner traverse-only access to parents it cannot pass.
// Parents the manager already opened for another runner of the same user are
// listed too, so they stay open while either runner needs them.
func addTraverse(ctx context.Context, h Host, acct Account, dir string) ([]string, error) {
	priors, err := loadPriors(acct.Name)
	if err != nil {
		return nil, err
	}
	var added []string
	for d := dir; d != filepath.Dir(d) && d != "."; d = filepath.Dir(d) {
		if _, managed := priors[d]; managed {
			added = append(added, d)
			continue
		}
		if h.CanAccess(ctx, acct, d, "traverse") {
			continue
		}
		added = append(added, d) // listed first, so a failed change is still undone
		if err := grantPath(h, acct, d, "traverse"); err != nil {
			return added, err
		}
	}
	return added, nil
}

func mergeGrant(grants []AppliedGrant, g AppliedGrant) []AppliedGrant {
	for i := range grants {
		if grants[i].Path == g.Path && grants[i].Access == g.Access {
			for _, t := range g.Traverse {
				if !contains(grants[i].Traverse, t) {
					grants[i].Traverse = append(grants[i].Traverse, t)
				}
			}
			return grants
		}
	}
	return append(grants, g)
}

func contains(list []string, s string) bool {
	for _, v := range list {
		if v == s {
			return true
		}
	}
	return false
}

func names(recs []*Record) string {
	var out []string
	for _, r := range recs {
		out = append(out, r.Request.Name)
	}
	return strings.Join(out, ", ")
}

func mergeRootless(a *RootlessState, b RootlessState) *RootlessState {
	if a == nil {
		a = &RootlessState{}
	}
	if b.SubIDs != "" {
		a.SubIDs = b.SubIDs
	}
	a.Linger = a.Linger || b.Linger
	return a
}

// applyIsolation brings the login and outbound policies in line with every
// managed runner, this one included unless it is being removed.
func applyIsolation(ctx context.Context, h Host, rec *Record) (string, error) {
	all, err := ListStrict() // a runner left out would lose its login and outbound limits
	if err != nil {
		return "", err
	}
	if rec != nil && !rec.removing {
		all = append(all, rec)
	}
	logins, outbound := policyTargets(h, all, rec)
	err = errors.Join(h.RestrictLogins(ctx, logins), h.RestrictOutbound(ctx, outbound))
	if rec == nil || rec.removing {
		return "Login and outbound policies updated for the remaining runners", err
	}
	var parts []string
	if rec.Request.IsRestricted() {
		parts = append(parts, "SSH and SFTP denied for "+rec.Request.User)
	}
	if rec.Request.Outbound == OutboundWeb {
		parts = append(parts, "outbound limited to DNS, HTTP and HTTPS")
	}
	if len(parts) == 0 {
		return "Standard profile: no login or outbound restriction", errSkip
	}
	return strings.Join(parts, "; "), err
}

func policyTargets(h Host, all []*Record, skip *Record) (logins []string, uids []int) {
	seenUser, seenUID := map[string]bool{}, map[int]bool{}
	for _, r := range all {
		if skip != nil && skip.removing && r.Request.Name == skip.Request.Name {
			continue
		}
		if r.Request.IsRestricted() && !seenUser[r.Request.User] {
			seenUser[r.Request.User] = true
			logins = append(logins, r.Request.User)
		}
		if r.Request.Outbound == OutboundWeb {
			if a, ok, err := h.LookupUser(r.Request.User); err == nil && ok && !seenUID[a.UID] {
				seenUID[a.UID] = true
				uids = append(uids, a.UID)
			}
		}
	}
	return logins, uids
}

func verify(ctx context.Context, h Host, rec *Record, acct Account) (string, error) {
	var problems []string
	ws := rec.Request.WorkspaceFor()
	if !h.CanAccess(ctx, acct, ws, "write") {
		problems = append(problems, "the runner cannot write its workspace "+ws)
	}
	for _, g := range rec.Grants {
		if g.Access == ReadOnly || g.Access == ReadWrite {
			if !h.CanAccess(ctx, acct, g.Path, "read") {
				problems = append(problems, "the runner cannot read "+g.Path)
			}
			if g.Access == ReadWrite && !h.CanAccess(ctx, acct, g.Path, "write") {
				problems = append(problems, "the runner cannot write "+g.Path)
			}
		}
	}
	checked := "workspace and granted folders"
	if owner := ownerUser(rec); owner != nil && rec.Owner != 0 && owner.HomeDir != "" {
		if h.CanAccess(ctx, acct, owner.HomeDir, "read") {
			problems = append(problems, "the runner can list your home folder "+owner.HomeDir+"; make it private with chmod o-rx "+owner.HomeDir)
		}
		checked += ", no access to " + owner.HomeDir
	}
	if rec.Request.Docker {
		var env []string
		if !rec.Request.DockerRootful {
			env = []string{fmt.Sprintf("DOCKER_HOST=unix:///run/user/%d/docker.sock", acct.UID)}
		}
		if _, err := h.RunAs(ctx, acct, "/", env, "docker", "version", "--format", "{{.Server.Version}}"); err != nil {
			problems = append(problems, "the runner cannot reach Docker")
		}
		checked += ", Docker"
	}
	st, err := h.ServiceState(ServiceName(rec.Request.Name))
	if (err != nil || !st.Running) && !rec.Request.JIT {
		problems = append(problems, "the runner service is not running")
	}
	rec.Controls = h.Controls(ctx, rec, acct)
	for _, c := range rec.Controls {
		if c.Available && !c.Enforced {
			problems = append(problems, c.Name+": "+c.Detail)
		}
	}
	if len(rec.Controls) > 0 {
		checked += ", isolation controls"
	}
	if len(problems) > 0 {
		return "", errors.New(strings.Join(problems, "; "))
	}
	return "Checked as " + acct.Name + ": " + checked, nil
}

// RemoveOptions are the separate removal choices offered to the user.
type RemoveOptions struct {
	Unregister      bool   `json:"unregister"`
	Token           string `json:"token,omitempty"` // removal token, never stored
	DeleteWorkspace bool   `json:"delete_workspace"`
	DeleteUser      bool   `json:"delete_user"`
	// Force cancels a running job and goes on when a step fails; what could not
	// be undone is reported and the runner is no longer managed here.
	Force bool `json:"force"`
}

// Remove stops and uninstalls a runner, undoing only what the manager added.
func Remove(ctx context.Context, h Host, name string, opts RemoveOptions, owner int, progress Progress) (*Record, error) {
	unlock, err := lockRunner(name)
	if err != nil {
		return nil, err
	}
	defer unlock()
	unlockHost, err := lockHost(ctx)
	if err != nil {
		return nil, err
	}
	defer unlockHost()
	if err := settleRename(name); err != nil {
		return nil, err
	}
	rec, err := LoadRecord(name)
	if err != nil {
		if opts.Force && !errors.Is(err, fs.ErrNotExist) {
			return removeDamaged(ctx, h, name, owner)
		}
		return nil, err
	}
	if owner != 0 && rec.Owner != owner {
		return nil, fmt.Errorf("runner %s belongs to another user of this computer", name)
	}
	acct, exists, lookupErr := h.LookupUser(rec.Request.User)
	if lookupErr != nil && !opts.Force {
		return nil, lookupErr
	}
	if exists {
		if err := guardJob(h, rec, opts.Force, "removal stops it"); err != nil {
			return nil, err
		}
	}
	if opts.Unregister && rec.Registered {
		if err := rec.Request.Target.Supported(); err != nil {
			return nil, fmt.Errorf("%w; remove it from this computer without unregistering, then delete it on that host's runner settings page", err)
		}
		if opts.Token == "" && !opts.Force {
			return nil, errors.New("unregistering needs a removal token or a connected account")
		}
	}
	if _, err := peers(rec); err != nil && !opts.Force { // checked before the service stops
		return nil, err
	}
	if s, err := ReadRunnerFolder(InstallDir(name)); err == nil { // before its files are deleted
		rec.RemoteID = s.ID
	}
	steps := []string{"stop service", "unregister", "docker access", "isolation", "folder access", "runner files", "workspace", "user"}
	again := rec.removal() == removalDone
	rec.removing, rec.forced, rec.Left = true, opts.Force, nil
	for i := range steps {
		rec.step("remove: " + steps[i]).Status = Pending
	}
	removeErr := run(ctx, rec, prefixed(steps), progress, func(step string) (string, error) {
		switch step {
		case "remove: docker access", "remove: folder access", "remove: user": // these need the account
			if lookupErr != nil {
				return "", lookupErr
			}
		}
		return removeStep(ctx, h, rec, acct, exists, strings.TrimPrefix(step, "remove: "), opts)
	})
	if removeErr != nil {
		return rec, removeErr
	}
	for _, s := range []string{"remove: stop service", "remove: runner files"} {
		if st := rec.step(s); st.Status == Failed { // forced, but it is still there, so it stays listed
			return rec, fmt.Errorf("%s: %s", s, st.Detail)
		}
	}
	for i := range rec.Steps {
		if s := &rec.Steps[i]; s.Status == Failed && strings.HasPrefix(s.Name, "remove: ") {
			rec.Left = append(rec.Left, strings.TrimPrefix(s.Name, "remove: ")+": "+s.Detail)
			s.Status = Skipped
		}
	}
	rec.Installed = false
	kept := rec.keptBySetup()
	if len(kept) == 0 || again { // removing it again also drops the entry of what was kept
		rec.Left = append(rec.Left, kept...)
		return rec, rec.delete()
	}
	return rec, rec.save()
}

// removeDamaged removes a runner whose journal cannot be read: its service and
// files, which are known by its name. Its user, work folder and access are
// unknown, so they stay. The journal is kept under another name.
func removeDamaged(ctx context.Context, h Host, name string, owner int) (*Record, error) {
	if owner != 0 { // the journal would have said whose runner this is
		if a, err := actorFor(h, owner); err != nil || !a.osAdmin {
			return nil, errors.New("the record of " + name + " is damaged, so nobody can tell whose runner it is; only an administrator can remove it")
		}
	}
	if err := errors.Join(h.RemoveService(ServiceName(name)), os.RemoveAll(InstallDir(name))); err != nil {
		return nil, err
	}
	_ = pruneSharedFiles(ctx) // only leaves unused files
	journal := filepath.Join(journalDir(), name+".json")
	if err := os.Rename(journal, journal+".damaged"); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	copies, _ := filepath.Glob(filepath.Join(stateDir(), "*", name+".json"))
	for _, c := range copies {
		if err := os.Remove(c); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return nil, err
		}
	}
	return &Record{Request: Request{Name: name}, Steps: []Step{
		{Name: "remove: stop service", Status: Done, Detail: "Service stopped and uninstalled"},
		{Name: "remove: runner files", Status: Done, Detail: "Deleted " + InstallDir(name)},
	}, Left: []string{"Its record was damaged, so its user, work folder, folder access and GitHub registration are unknown and stay. The record is kept as " + journal + ".damaged"}}, nil
}

func prefixed(steps []string) []string {
	out := make([]string, len(steps))
	for i, s := range steps {
		out[i] = "remove: " + s
	}
	return out
}

func removeStep(ctx context.Context, h Host, rec *Record, acct Account, exists bool, step string, opts RemoveOptions) (string, error) {
	req := &rec.Request
	switch step {
	case "stop service":
		return "Service stopped and uninstalled", h.RemoveService(ServiceName(req.Name))
	case "unregister":
		if !rec.Registered {
			return "Not registered", errSkip
		}
		if !opts.Unregister {
			return "Kept on GitHub. Delete it there or with a connected account", errSkip
		}
		if opts.Token == "" {
			return "", errors.New("no removal token; GitHub lists it as offline until you delete it there")
		}
		if !exists {
			return "", errors.New("the runner user is gone; delete the runner on GitHub with a connected account")
		}
		out, err := h.RunAs(ctx, acct, InstallDir(req.Name), []string{"ACTIONS_RUNNER_INPUT_TOKEN=" + opts.Token}, configCommand, "remove")
		if err != nil {
			return "", fmt.Errorf("GitHub removal failed: %s", tail(Redact(out, opts.Token), 6))
		}
		rec.Registered = false
		return "Removed from " + req.Target.URL(), nil
	case "docker access":
		return removeDocker(ctx, h, rec, acct, exists)
	case "isolation":
		return applyIsolation(ctx, h, rec)
	case "folder access":
		if len(rec.Grants) == 0 || !exists {
			return "No folder access was added", errSkip
		}
		return releaseGrants(h, rec, acct)
	case "runner files":
		if err := os.RemoveAll(InstallDir(req.Name)); err != nil {
			return "", err
		}
		detail := "Deleted " + InstallDir(req.Name)
		if err := pruneSharedFiles(ctx); err != nil { // only leaves unused files: not worth stopping the removal
			detail += "; unused shared runner files stay until the next update or removal: " + err.Error()
		}
		return detail, nil
	case "workspace":
		ws := firstSet(rec.Workspace, req.WorkspaceFor())
		if !opts.DeleteWorkspace {
			return "Kept " + ws, errSkip
		}
		if !rec.WorkspaceCreated {
			if gone(ws) {
				return "Already deleted " + ws, errSkip // by an earlier attempt
			}
			return "Kept: the workspace existed before setup", errSkip
		}
		if err := os.RemoveAll(ws); err != nil {
			return "", err
		}
		rec.WorkspaceCreated = false
		return "Deleted " + ws, nil
	case "user":
		others, err := peers(rec)
		if err != nil {
			return "", err
		}
		if len(others) > 0 {
			if rec.UserCreated {
				if err := handOver(others[0], func(r *Record) { r.UserCreated = true }); err != nil {
					return "", err
				}
				rec.UserCreated = false
			}
			return "Kept " + req.User + ": other runners use it (" + names(others) + ")", errSkip
		}
		if !opts.DeleteUser || !rec.UserCreated {
			if exists {
				if err := h.ReleaseRights(acct); err != nil { // the last runner of a kept user
					return "", err
				}
			}
			if !opts.DeleteUser {
				return "Kept user " + req.User, errSkip
			}
			return "Kept: " + req.User + " existed before setup", errSkip
		}
		if exists {
			if err := h.DeleteUser(acct); err != nil {
				return "", err
			}
		}
		if err := saveAddedRights(req.User, nil); err != nil { // the account and its rights are gone
			return "", err
		}
		rec.UserCreated = false
		return "Deleted user " + req.User + " and its home folder", nil
	}
	return "", errors.New("unknown removal step")
}

// removeDocker undoes the Docker access this runner set up, unless another
// runner of the same user still uses it; then that runner takes it over.
func removeDocker(ctx context.Context, h Host, rec *Record, acct Account, exists bool) (string, error) {
	others, err := peers(rec)
	if err != nil {
		return "", err
	}
	var heir *Record
	for _, p := range others {
		if p.Request.Docker && p.Request.DockerRootful == rec.Request.DockerRootful {
			heir = p
		}
	}
	switch {
	case !exists || (!rec.DockerAdded && rec.Rootless == nil):
		return "No Docker access was added", errSkip
	case heir != nil:
		err := handOver(heir, func(r *Record) {
			r.DockerAdded = r.DockerAdded || rec.DockerAdded
			if rec.Rootless != nil {
				r.Rootless = mergeRootless(r.Rootless, *rec.Rootless)
			}
		})
		rec.DockerAdded, rec.Rootless = false, nil
		return "Kept: " + heir.Request.Name + " still uses Docker as " + acct.Name, errors.Join(err, errSkip)
	case rec.Rootless != nil:
		if err := h.DisableRootless(ctx, acct, *rec.Rootless); err != nil {
			return "", err
		}
		rec.Rootless = nil
		return "Removed rootless Docker for " + acct.Name + " and its data", nil
	}
	if _, err := h.DockerGroup(acct, false); err != nil {
		return "", err
	}
	rec.DockerAdded = false
	return "Removed " + acct.Name + " from the docker group", nil
}

// releaseGrants restores the original access on every path this runner was
// granted. A path another runner of the same user still needs keeps the
// manager's access when that runner needs at least as much; otherwise it is
// restored and then granted again at that runner's level.
func releaseGrants(h Host, rec *Record, acct Account) (string, error) {
	others, err := peers(rec)
	if err != nil {
		return "", err
	}
	need := map[string]int{} // strongest access peers need per path
	for _, r := range others {
		for _, g := range r.Grants {
			if g.Access != "workspace" {
				need[g.Path] = max(need[g.Path], strength(g.Access))
			}
			for _, t := range g.Traverse {
				need[t] = max(need[t], strength("traverse"))
			}
		}
	}
	var problems []error
	var kept []AppliedGrant
	var shared, released []string
	release := func(path, access string) error {
		if n, ok := need[path]; ok && n >= strength(access) {
			shared = append(shared, path)
			return nil
		}
		released = append(released, path)
		return releasePath(h, acct, path)
	}
	for i := len(rec.Grants) - 1; i >= 0; i-- { // newest first, so each restore sees what it saw
		g := rec.Grants[i]
		var err error
		for j := len(g.Traverse) - 1; j >= 0; j-- {
			err = errors.Join(err, release(g.Traverse[j], "traverse"))
		}
		if g.Access != "workspace" {
			err = errors.Join(err, release(g.Path, g.Access))
		}
		if err != nil {
			problems = append(problems, err)
			kept = append(kept, g)
		}
	}
	// A restore also removed the user's access below the path; give back what
	// the other runners need there.
	for path := range need {
		for _, r := range released {
			if within(path, r) {
				shared = append(shared, path)
				problems = append(problems, regrant(h, others, acct, path))
				break
			}
		}
	}
	rec.Grants = kept
	detail := "Restored the original folder access"
	if len(shared) > 0 {
		detail += "; kept the access other runners of this user need on " + strings.Join(shared, ", ") + " (" + names(others) + ")"
	}
	return detail, errors.Join(problems...)
}

func strength(access string) int {
	return map[string]int{"traverse": 1, ReadOnly: 2, ReadWrite: 3}[access]
}

func regrant(h Host, others []*Record, acct Account, path string) error {
	best := ""
	for _, r := range others {
		for _, g := range r.Grants {
			if g.Path == path && g.Access != "workspace" && strength(g.Access) > strength(best) {
				best = g.Access
			}
			if contains(g.Traverse, path) && best == "" {
				best = "traverse"
			}
		}
	}
	return grantPath(h, acct, path, best)
}

// Control starts, stops, restarts, enables or disables a runner service.
// Stopping a busy runner cancels its job, so it needs force.
func Control(ctx context.Context, h Host, name, action string, force bool, owner int) error {
	switch action {
	case "start", "stop", "restart", "enable", "disable":
	default:
		return errors.New("action must be start, stop, restart, enable or disable")
	}
	rec, err := LoadRecord(name)
	if err != nil {
		return err
	}
	if owner != 0 && rec.Owner != owner {
		return fmt.Errorf("runner %s belongs to another user of this computer", name)
	}
	unlock, err := lockRunner(name)
	if err != nil {
		return err
	}
	defer unlock()
	if action == "stop" || action == "restart" {
		if err := guardJob(h, rec, force, action+" would stop it"); err != nil {
			return err
		}
	}
	return h.ControlService(ServiceName(name), action)
}

// Logs returns recent service and runner diagnostic lines, redacted.
func Logs(h Host, name string, lines int, owner int) (string, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return "", err
	}
	if owner != 0 && rec.Owner != owner {
		return "", fmt.Errorf("runner %s belongs to another user of this computer", name)
	}
	if lines <= 0 || lines > 2000 {
		lines = 200
	}
	out, err := h.Logs(rec, lines)
	return Redact(out, ""), err
}

var secretPattern = regexp.MustCompile(`\b(gh[pousr]_[A-Za-z0-9_]{20,}|github_pat_[A-Za-z0-9_]{20,}|[A-Z0-9]{29})\b`)

// Redact removes tokens from text before it is shown or returned.
func Redact(text, token string) string {
	if token != "" {
		text = strings.ReplaceAll(text, token, "[redacted]")
	}
	return secretPattern.ReplaceAllString(text, "[redacted]")
}

func firstSet(a, b string) string {
	if a != "" {
		return a
	}
	return b
}

func gone(path string) bool {
	_, err := os.Lstat(path)
	return errors.Is(err, fs.ErrNotExist)
}

// failure explains a failed command: its last lines, or the error when it
// printed nothing (it may not have started at all).
func failure(out string, err error) string {
	if t := tail(out, 3); t != "" {
		return t
	}
	return err.Error()
}

func tail(text string, n int) string {
	lines := strings.Split(strings.TrimSpace(text), "\n")
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	return strings.Join(lines, " / ")
}
