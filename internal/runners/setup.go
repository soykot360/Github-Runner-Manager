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
	"strconv"
	"strings"

	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

// Progress receives step updates for the progress view.
type Progress func(Step)

// Install applies a setup, or resumes one that failed or was interrupted. A
// retry must repeat the recorded request. token is the registration token; it
// is only needed until registration succeeds and is never stored.
func Install(ctx context.Context, h Host, req Request, token string, owner int, progress Progress) (*Record, error) {
	if err := req.Validate(); err != nil {
		return nil, err
	}
	unlock, err := lockRunner(req.Name)
	if err != nil {
		return nil, err
	}
	defer unlock()
	rec, err := LoadRecord(req.Name)
	switch {
	case errors.Is(err, fs.ErrNotExist):
		rec = &Record{Request: req, Owner: owner}
	case err != nil:
		return nil, err
	case owner != 0 && rec.Owner != owner:
		return nil, fmt.Errorf("runner %s belongs to another user of this computer", req.Name)
	case !sameRequest(rec.Request, req):
		return nil, fmt.Errorf("a runner named %s already exists with different settings; remove it or choose another name", req.Name)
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
func Repair(ctx context.Context, h Host, name string, owner int, progress Progress) (*Record, error) {
	unlock, err := lockRunner(name)
	if err != nil {
		return nil, err
	}
	defer unlock()
	rec, err := LoadRecord(name)
	switch {
	case err != nil:
		return nil, err
	case owner != 0 && rec.Owner != owner:
		return nil, fmt.Errorf("runner %s belongs to another user of this computer", name)
	case !rec.Registered:
		return nil, errors.New("this runner never finished registering; retry setup with a fresh registration token")
	}
	if acct, ok, err := h.LookupUser(rec.Request.User); err != nil || (ok && (acct.UID == 0 || acct.Admin)) {
		return nil, errors.Join(err, fmt.Errorf("%s is an administrator; runners must use a non-admin user", rec.Request.User))
	}
	for _, s := range []string{StepDirectories, StepFolders, StepDocker, StepService, StepVerify} {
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
		if err != nil && !errors.Is(err, errSkip) {
			return errors.Join(fmt.Errorf("%s: %w", name, err), saveErr)
		}
		if saveErr != nil {
			return saveErr
		}
	}
	return nil
}

var errSkip = errors.New("skipped")

func sameRequest(a, b Request) bool {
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
		if _, err := os.Stat(filepath.Join(InstallDir(req.Name), "config.sh")); err == nil {
			if info, err := os.Lstat(InstallDir(req.Name)); err == nil && ownerOf(info) == 0 {
				return "Runner files already in place", chownTree(InstallDir(req.Name), acct) // an earlier handover stopped partway
			}
			return "Runner files already in place", nil
		}
		if err := h.Stage(ctx, InstallDir(req.Name)); err != nil {
			return "", err
		}
		rec.Version = runnerpkg.Version
		return "Verified official runner " + runnerpkg.Version, chownTree(InstallDir(req.Name), acct)
	case StepDependencies:
		missing, err := h.MissingDependencies()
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
	case StepRegister:
		if rec.Registered {
			return "Already registered", nil
		}
		if token == "" {
			return "", errors.New("a registration token is needed to finish; get a fresh one from GitHub and retry")
		}
		out, err := h.RunAs(ctx, acct, InstallDir(req.Name), []string{"ACTIONS_RUNNER_INPUT_TOKEN=" + token}, "./config.sh", configArgs(req)...)
		if err != nil {
			return "", fmt.Errorf("GitHub registration failed: %s", tail(Redact(out, token), 6))
		}
		rec.Registered = true
		return "Registered with " + req.Target.URL(), nil
	case StepService:
		if err := h.InstallService(rec, acct); err != nil {
			return "", err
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
	owner, _ := user.LookupId(strconv.Itoa(rec.Owner))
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
	case owner != nil && strconv.Itoa(acct.UID) == owner.Uid && rec.Owner != 0:
		return "", errors.New("the runner cannot use your own account, because jobs could then read your GitHub credentials")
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
	if err := os.Chown(install, acct.UID, acct.GID); err != nil {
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
		owner, _ := user.LookupId(strconv.Itoa(rec.Owner))
		if _, err := GrantProblem(resolvedParent, owner); err != nil {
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
	uid := ownerOf(info)
	if owner != nil && uid != 0 && strconv.Itoa(uid) != owner.Uid {
		return "", fmt.Errorf("%s belongs to another user", resolved)
	}
	homes := regexp.MustCompile(`^/(home|Users)/([^/]+)`)
	if m := homes.FindStringSubmatch(resolved); m != nil && m[2] != "Shared" && (owner == nil || (owner.HomeDir != m[0] && !strings.HasPrefix(owner.HomeDir, m[0]+"/"))) {
		return "", fmt.Errorf("%s is inside another user's home folder", resolved)
	}
	if owner != nil && owner.HomeDir != "" {
		if resolved == owner.HomeDir {
			return "", errors.New("grant a folder inside your home, not the whole home folder")
		}
		for _, private := range []string{".ssh", ".gnupg", ".config", ".local/share", "Library", ".docker", ".aws", ".kube", ".netrc"} {
			p := filepath.Join(owner.HomeDir, private)
			if resolved == p || strings.HasPrefix(resolved, p+"/") || strings.HasPrefix(p, resolved+"/") {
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
	owner, _ := user.LookupId(strconv.Itoa(rec.Owner))
	var done []string
	for _, f := range rec.Request.Folders {
		resolved, err := GrantProblem(f.Path, owner)
		if err != nil {
			return "", err
		}
		if err := h.Grant(resolved, acct, f.Access); err != nil {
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
func addTraverse(ctx context.Context, h Host, acct Account, dir string) ([]string, error) {
	var added []string
	for d := dir; d != "/" && d != "."; d = filepath.Dir(d) {
		if h.CanAccess(ctx, acct, d, "traverse") {
			continue
		}
		if err := h.Grant(d, acct, "traverse"); err != nil {
			return added, err
		}
		added = append(added, d)
	}
	return added, nil
}

func mergeGrant(grants []AppliedGrant, g AppliedGrant) []AppliedGrant {
	for i := range grants {
		if grants[i].Path == g.Path && grants[i].Access == g.Access {
			grants[i].Traverse = append(grants[i].Traverse, g.Traverse...)
			return grants
		}
	}
	return append(grants, g)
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
	if owner, err := user.LookupId(strconv.Itoa(rec.Owner)); err == nil && rec.Owner != 0 && owner.HomeDir != "" {
		if h.CanAccess(ctx, acct, owner.HomeDir, "read") {
			problems = append(problems, "the runner can list your home folder "+owner.HomeDir)
		}
		checked += ", no access to " + owner.HomeDir
	}
	if rec.Request.Docker {
		if _, err := h.RunAs(ctx, acct, "/", nil, "docker", "version", "--format", "{{.Server.Version}}"); err != nil {
			problems = append(problems, "the runner cannot reach Docker")
		}
		checked += ", Docker"
	}
	st, err := h.ServiceState(ServiceName(rec.Request.Name))
	if err != nil || !st.Running {
		problems = append(problems, "the runner service is not running")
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
	Force           bool   `json:"force"`
}

// Remove stops and uninstalls a runner, undoing only what the manager added.
func Remove(ctx context.Context, h Host, name string, opts RemoveOptions, owner int, progress Progress) (*Record, error) {
	unlock, err := lockRunner(name)
	if err != nil {
		return nil, err
	}
	defer unlock()
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	if owner != 0 && rec.Owner != owner {
		return nil, fmt.Errorf("runner %s belongs to another user of this computer", name)
	}
	acct, exists, err := h.LookupUser(rec.Request.User)
	if err != nil {
		return nil, err
	}
	if exists && h.Busy(acct) && !opts.Force {
		return nil, errors.New("the runner is running a job; wait for it to finish or force removal")
	}
	if opts.Unregister && rec.Registered && opts.Token == "" {
		return nil, errors.New("unregistering needs a removal token or a connected account")
	}
	steps := []string{"stop service", "unregister", "docker access", "folder access", "runner files", "workspace", "user"}
	for i := range steps {
		rec.step("remove: " + steps[i]).Status = Pending
	}
	removeErr := run(ctx, rec, prefixed(steps), progress, func(step string) (string, error) {
		return removeStep(ctx, h, rec, acct, exists, strings.TrimPrefix(step, "remove: "), opts)
	})
	if removeErr != nil {
		return rec, removeErr
	}
	rec.Installed = false
	if !rec.UserCreated && !rec.WorkspaceCreated {
		return rec, rec.delete()
	}
	return rec, rec.save()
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
		if !exists {
			return "", errors.New("the runner user is gone; delete the runner on GitHub with a connected account")
		}
		out, err := h.RunAs(ctx, acct, InstallDir(req.Name), []string{"ACTIONS_RUNNER_INPUT_TOKEN=" + opts.Token}, "./config.sh", "remove")
		if err != nil {
			return "", fmt.Errorf("GitHub removal failed: %s", tail(Redact(out, opts.Token), 6))
		}
		rec.Registered = false
		return "Removed from " + req.Target.URL(), nil
	case "docker access":
		if !rec.DockerAdded || !exists {
			return "No Docker access was added", errSkip
		}
		if _, err := h.DockerGroup(acct, false); err != nil {
			return "", err
		}
		rec.DockerAdded = false
		return "Removed " + req.User + " from the docker group", nil
	case "folder access":
		if len(rec.Grants) == 0 || !exists {
			return "No folder access was added", errSkip
		}
		var problems []error
		var kept []AppliedGrant
		for _, g := range rec.Grants {
			var err error
			if g.Access != "workspace" {
				err = h.Revoke(g.Path, acct, g.Access)
			}
			for _, t := range g.Traverse {
				err = errors.Join(err, h.Revoke(t, acct, "traverse"))
			}
			if err != nil {
				problems = append(problems, err)
				kept = append(kept, g)
			}
		}
		rec.Grants = kept
		return "Revoked the folder access the manager added", errors.Join(problems...)
	case "runner files":
		return "Deleted " + InstallDir(req.Name), os.RemoveAll(InstallDir(req.Name))
	case "workspace":
		ws := firstSet(rec.Workspace, req.WorkspaceFor())
		if !opts.DeleteWorkspace {
			return "Kept " + ws, errSkip
		}
		if !rec.WorkspaceCreated {
			return "Kept: the workspace existed before setup", errSkip
		}
		if err := os.RemoveAll(ws); err != nil {
			return "", err
		}
		rec.WorkspaceCreated = false
		return "Deleted " + ws, nil
	case "user":
		if !opts.DeleteUser {
			return "Kept user " + req.User, errSkip
		}
		if !rec.UserCreated {
			return "Kept: " + req.User + " existed before setup", errSkip
		}
		if exists {
			if err := h.DeleteUser(acct); err != nil {
				return "", err
			}
		}
		rec.UserCreated = false
		return "Deleted user " + req.User + " and its home folder", nil
	}
	return "", errors.New("unknown removal step")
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
		if acct, ok, _ := h.LookupUser(rec.Request.User); ok && h.Busy(acct) && !force {
			return errors.New("the runner is running a job and stopping it would cancel the job; wait for it to finish or force the action")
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

// chownTree hands a freshly staged, root-only tree to the runner user. The top
// folder goes last: until then the runner cannot reach inside to swap paths.
func chownTree(root string, a Account) error {
	err := filepath.WalkDir(root, func(p string, _ fs.DirEntry, err error) error {
		if err != nil || p == root {
			return err
		}
		return os.Lchown(p, a.UID, a.GID)
	})
	if err != nil {
		return err
	}
	return os.Lchown(root, a.UID, a.GID)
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

func tail(text string, n int) string {
	lines := strings.Split(strings.TrimSpace(text), "\n")
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	return strings.Join(lines, " / ")
}
