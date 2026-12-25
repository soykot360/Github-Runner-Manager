package runners

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
)

// GitHub has no way to rename a runner, so a rename registers it again under
// the new name. Its files, work folder, user and access stay as they are.

// renamedRequest returns rec's settings under a new name, or why it cannot
// have that name. It changes nothing.
func renamedRequest(rec *Record, to string) (Request, error) {
	name := rec.Request.Name
	want := rec.Request
	want.Name = to
	if rec.Registered {
		want.Adopt = "" // taken over already; the new registration is its own
	}
	switch {
	case strings.EqualFold(name, to):
		return want, errors.New("choose a name that differs in more than upper and lower case")
	case rec.removal() != removalNone:
		return want, fmt.Errorf("%s was removed; set it up again under the new name", name)
	case want.Adopt != "":
		return want, fmt.Errorf("finish adopting %s before renaming it", name)
	}
	if err := errors.Join(want.Validate(), want.Target.Supported()); err != nil {
		return want, err
	}
	return want, nil
}

func nameFree(name string) error {
	if _, err := LoadRecord(name); !errors.Is(err, fs.ErrNotExist) {
		return fmt.Errorf("a runner named %s is already managed here", name)
	}
	return nil
}

// PlanRename lists what a rename changes, without changing anything.
func PlanRename(name, to string) ([]ReviewItem, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	want, err := renamedRequest(rec, to)
	if err == nil {
		err = nameFree(to)
	}
	if err != nil {
		return nil, err
	}
	github := "Registers " + to + " at " + want.Target.URL() + " and removes " + name + " there. GitHub gives it a new runner ID; earlier jobs keep the old name"
	if want.JIT {
		github = "Nothing is registered now; the next job registers under the new name"
	}
	files := InstallDir(name) + " becomes " + InstallDir(to)
	if want.Workspace == "" {
		files += "; the work folder becomes " + DefaultWorkspace(to) + " with everything in it"
	}
	return []ReviewItem{
		jobState(NativeHost(), rec),
		{Title: "GitHub", Detail: github},
		{Title: "Service", Detail: ServiceName(name) + " is replaced by " + ServiceName(to)},
		{Title: "Folders", Detail: files},
		{Title: "User and access", Detail: want.User + " stays, with its folders, Docker access and tools"},
	}, nil
}

// PrepareRename does the GitHub part of a rename with an account: it reads the
// labels and group the runner has there now, which may have changed since
// setup, and requests the two tokens. force goes on without what GitHub
// refuses about the old registration. rec may come from another computer.
func PrepareRename(ctx context.Context, c *githubapi.Client, rec *Record, to string, force bool) (want Request, registration, removal string, err error) {
	if want, err = renamedRequest(rec, to); err != nil || want.JIT {
		return want, "", "", err
	}
	if rec.Registered {
		if err := readFromGitHub(ctx, c, rec, &want); err != nil && (!force || ctx.Err() != nil) {
			return want, "", "", err
		}
		if removal, err = AccountToken(c, want.Target, true)(ctx); err != nil && (!force || ctx.Err() != nil) {
			return want, "", "", err
		}
	}
	registration, err = AccountToken(c, want.Target, false)(ctx)
	return want, registration, removal, err
}

func readFromGitHub(ctx context.Context, c *githubapi.Client, rec *Record, want *Request) error {
	t := want.Target
	found, err := FindRemote(ctx, c, t, rec.Request.Name)
	if err != nil {
		return err
	}
	var labels []string
	for _, l := range found.Labels {
		if l.Type == "custom" {
			labels = append(labels, l.Name)
		}
	}
	group := want.Group
	if t.Scope == "org" && found.GroupID != 0 {
		groups, err := c.RunnerGroups(ctx, t.Scope, t.Name)
		if err != nil {
			return err
		}
		for _, g := range groups {
			if g.ID == found.GroupID {
				if group = g.Name; g.Default {
					group = ""
				}
			}
		}
	}
	now := *want
	now.Labels, now.Group = labels, group
	if now.Validate() == nil { // otherwise keep the settings saved here
		*want = now
	}
	return nil
}

// RenamedWith is PrepareRename for tokens pasted from GitHub: the labels and
// group are the ones saved here.
func RenamedWith(rec *Record, to string) (Request, error) { return renamedRequest(rec, to) }

// RenameHost applies a prepared rename on this computer through the helper.
func RenameHost(ctx context.Context, name string, want Request, registration, removal string, force bool, progress Progress) (*Record, error) {
	return result(Call(ctx, HelperRequest{Op: "rename", Name: name, Request: &want, Token: registration, Remove: &RemoveOptions{Token: removal}, Force: force}, progress))
}

// Rename gives a runner a new name. Until its files move, a failure leaves it
// under the old name; after that it is an unfinished setup under the new one,
// which the usual retry finishes. force cancels a running job and goes on when
// GitHub does not remove the old registration.
func Rename(ctx context.Context, h Host, name string, want Request, registration, removal string, owner int, force bool, progress Progress) (*Record, error) {
	to := want.Name
	want.Replace = false             // only for one setup, never saved
	if strings.EqualFold(name, to) { // the two locks would be the same file on some systems
		return nil, errors.New("choose a name that differs in more than upper and lower case")
	}
	for _, n := range []string{name, to} {
		unlock, err := lockRunner(n)
		if err != nil {
			return nil, err
		}
		defer unlock()
	}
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
		return nil, err
	}
	if owner != 0 && rec.Owner != owner {
		return nil, fmt.Errorf("runner %s belongs to another user of this computer", name)
	}
	allowed, err := renamedRequest(rec, to)
	if err == nil {
		err = nameFree(to)
	}
	if err != nil {
		return nil, err
	}
	allowed.Labels, allowed.Group = want.Labels, want.Group
	if err := want.Validate(); err != nil {
		return nil, err
	}
	if !sameRequest(allowed, want) {
		return nil, errors.New("a rename changes only the name, labels and group")
	}
	switch {
	case !want.JIT && registration == "":
		return nil, errors.New("renaming registers the runner again: it needs a registration token or a connected account")
	case rec.Registered && removal == "" && !force:
		return nil, errors.New("renaming removes the old name from GitHub: it needs a removal token or a connected account")
	}
	moves, workspace := renameMoves(rec, to)
	for _, m := range moves {
		if !gone(m[1]) {
			return nil, fmt.Errorf("%s already exists; choose another name, or delete that folder if nothing uses it", m[1])
		}
	}
	if _, err := peers(rec); err != nil { // checked before the service stops
		return nil, err
	}
	acct, ok, err := h.LookupUser(rec.Request.User)
	if err != nil || !ok {
		return nil, errors.Join(err, fmt.Errorf("user %s no longer exists", rec.Request.User))
	}
	if err := guardJob(h, rec, force, "renaming registers it again"); err != nil {
		return nil, err
	}
	before, err := h.ServiceState(ServiceName(name))
	if err != nil {
		return nil, err
	}
	stopped := before.Installed && !before.Running // also a JIT runner, which starts for each job

	note(progress, "rename", "Stopping "+name)
	if err := h.RemoveService(ServiceName(name)); err != nil {
		return nil, err
	}
	version, err := settleVersion(InstallDir(name))
	if err != nil {
		if before.Installed {
			err = errors.Join(err, h.InstallService(rec, acct))
		}
		return nil, err
	}
	rec.Version = firstSet(version, rec.Version)
	if rec.Registered {
		note(progress, "rename", "Removing "+name+" from GitHub")
		out, err := "no removal token", errors.New("no removal token")
		if removal != "" {
			out, err = h.RunAs(ctx, acct, InstallDir(name), []string{"ACTIONS_RUNNER_INPUT_TOKEN=" + removal}, configCommand, "remove")
		}
		if err != nil && (!force || ctx.Err() != nil) {
			err = fmt.Errorf("GitHub did not remove the old name: %s", tail(Redact(out, removal), 6))
			if before.Installed {
				err = errors.Join(err, h.InstallService(rec, acct))
			}
			if stopped {
				err = errors.Join(err, h.ControlService(ServiceName(name), "stop"))
			}
			return nil, err
		}
		if err != nil {
			note(progress, "rename", name+" stays listed on GitHub as offline until you delete it there")
		}
		removeRegistration(name)
	}
	// From here on the old name is an unfinished setup until the new one is saved.
	rec.Registered, rec.Installed, rec.RenamingTo = false, false, to
	for _, s := range []string{StepRegister, StepService, StepVerify} {
		rec.step(s).Status = Pending
	}
	if err := rec.save(); err != nil {
		return rec, err
	}

	next := *rec
	next.Request, next.Workspace, next.Steps = want, workspace, []Step{}
	next.RenamingTo = ""
	next.UserFor = firstSet(rec.UserFor, name)
	next.Grants = slices.Clone(rec.Grants)
	for i := range next.Grants {
		if next.Grants[i].Access == "workspace" {
			next.Grants[i].Path = workspace
		}
	}
	note(progress, "rename", "Moving its files to "+InstallDir(to))
	var moved [][2]string
	undo := func(cause error) error {
		for _, m := range slices.Backward(moved) {
			cause = errors.Join(cause, os.Rename(m[1], m[0]))
		}
		return cause
	}
	for _, m := range moves {
		if gone(m[0]) {
			continue // setup stopped before creating it
		}
		if err := renameSettled(m[0], m[1]); err != nil {
			return rec, undo(err)
		}
		moved = append(moved, m)
	}
	if err := next.save(); err != nil {
		return rec, undo(err)
	}
	unfinished := func(err error) error { // the Desktop reads "is now named"
		return fmt.Errorf("%s is now named %s, but its setup did not finish: %w", name, to, err)
	}
	if err := errors.Join(rec.delete(), renameTools(name, to)); err != nil {
		return &next, unfinished(err)
	}
	err = finish(&next, run(ctx, &next, installSteps, progress, func(step string) (string, error) {
		return installStep(ctx, h, &next, step, registration)
	}))
	if err == nil && stopped && !want.JIT {
		err = h.ControlService(ServiceName(to), "stop") // as it was
	}
	if err != nil {
		return &next, unfinished(err)
	}
	return &next, nil
}

// renameMoves lists the folders a rename moves, and the new work folder.
func renameMoves(rec *Record, to string) (moves [][2]string, workspace string) {
	moves, workspace = [][2]string{{InstallDir(rec.Request.Name), InstallDir(to)}}, rec.Workspace
	if workspace != "" && rec.Request.Workspace == "" {
		workspace = filepath.Join(filepath.Dir(workspace), to)
		moves = append(moves, [2]string{rec.Workspace, workspace})
	}
	return moves, workspace
}

// settleRename cleans up after a rename cut off while it moved the folders,
// for example by a power failure: it moves them back, or drops the old record
// when the new one was already saved.
func settleRename(name string) error {
	rec, err := LoadRecord(name)
	if err != nil || rec.RenamingTo == "" {
		return nil // the caller reports a missing or damaged record
	}
	to := rec.RenamingTo
	if _, err := LoadRecord(to); err == nil {
		if err := errors.Join(rec.delete(), renameTools(name, to)); err != nil {
			return err
		}
		return fmt.Errorf("%s is now named %s, but its setup did not finish: finish it under that name", name, to)
	} else if !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	moves, _ := renameMoves(rec, to)
	for _, m := range slices.Backward(moves) {
		if gone(m[0]) && !gone(m[1]) {
			if err := os.Rename(m[1], m[0]); err != nil {
				return err
			}
		}
	}
	rec.RenamingTo = ""
	return rec.save()
}

// renameTools moves the runner's toolchains and pins to its new name.
func renameTools(name, to string) error {
	st, err := LoadToolState()
	if err != nil {
		return err
	}
	changed := false
	swap := func(runner *string) {
		if *runner == name {
			*runner, changed = to, true
		}
	}
	for i := range st.Attached {
		swap(&st.Attached[i].Runner)
	}
	for i := range st.Pins {
		swap(&st.Pins[i].Runner)
	}
	for i := range st.History {
		swap(&st.History[i].Runner)
	}
	if !changed {
		return nil
	}
	return saveToolState(st)
}

// MaxJobs is the most jobs at the same time that one runner's copies may take.
const MaxJobs = 16

// ScalePlan is what changes a runner to take a number of jobs at the same
// time. GitHub gives a runner one job at a time, so more jobs need copies:
// NAME-1 is the runner itself, NAME-2, NAME-3 and so on are its copies.
type ScalePlan struct {
	Add    []Request `json:"add"`              // copies to set up
	Remove []string  `json:"remove"`           // copies to remove, highest number first
	Rename string    `json:"rename,omitempty"` // the numbered name for the runner itself
}

// PlanScale works out the copies to add or remove, changing nothing.
func PlanScale(name string, jobs int) (ScalePlan, error) {
	plan := ScalePlan{Add: []Request{}, Remove: []string{}}
	if jobs < 1 || jobs > MaxJobs {
		return plan, fmt.Errorf("choose from 1 to %d jobs at the same time", MaxJobs)
	}
	rec, err := LoadRecord(name)
	if err != nil {
		return plan, err
	}
	switch {
	case rec.Request.JIT:
		return plan, errors.New("a just-in-time runner takes one job at a time; clone it to serve more")
	case rec.removal() != removalNone:
		return plan, fmt.Errorf("%s was removed", name)
	}
	all, err := List()
	if err != nil {
		return plan, err
	}
	taken := map[string]bool{}
	for _, r := range all {
		taken[strings.ToLower(r.Request.Name)] = true
		if first, _ := numbered(name); r.Request.Name != name && r.removal() == removalNone && sameJobs(r, rec) {
			if base, n := numbered(r.Request.Name); base == first && n < 2 && isCopy(name) {
				return plan, fmt.Errorf("%s is a copy of %s; change the number of jobs there", name, r.Request.Name)
			}
		}
	}
	base := strings.TrimSuffix(name, "-1")
	var copies []*Record
	for _, r := range all {
		if b, n := numbered(r.Request.Name); b == base && n > 1 && r.removal() == removalNone && sameJobs(r, rec) {
			copies = append(copies, r)
		}
	}
	slices.SortFunc(copies, func(a, b *Record) int {
		_, x := numbered(a.Request.Name)
		_, y := numbered(b.Request.Name)
		return x - y
	})
	for _, r := range copies[:min(len(copies), jobs-1)] {
		if !r.Complete() { // an earlier attempt stopped partway: finish it
			plan.Add = append(plan.Add, r.Request)
		}
	}
	unfinished := len(plan.Add)
	for i := len(copies) - 1; i >= jobs-1; i-- {
		plan.Remove = append(plan.Remove, copies[i].Request.Name)
	}
	for i := 2; len(plan.Add)-unfinished < jobs-1-len(copies); i++ {
		copyName := base + "-" + strconv.Itoa(i)
		if taken[strings.ToLower(copyName)] {
			continue
		}
		req, err := CloneRequest(name, copyName)
		if err != nil {
			return plan, err
		}
		plan.Add = append(plan.Add, req)
	}
	if jobs > 1 && name == base && !taken[strings.ToLower(base+"-1")] {
		if _, err := renamedRequest(rec, base+"-1"); err == nil { // a name too long for a number stays
			plan.Rename = base + "-1"
		}
	}
	return plan, nil
}

// Review lists what the plan does to name, for people.
func (p ScalePlan) Review(name string) ([]ReviewItem, error) {
	var items, jobs []ReviewItem
	running := func(runner string, plan []ReviewItem) {
		if j := plan[0]; j.Risk != "" { // the running-job check comes first
			j.Detail = runner + ": " + j.Detail
			jobs = append(jobs, j)
		}
	}
	if len(p.Add) > 0 {
		var added []string
		for _, r := range p.Add {
			added = append(added, r.Name+" (user "+r.User+")")
		}
		items = append(items, ReviewItem{Title: "Add", Detail: strings.Join(added, ", ") + ", with the settings of " + name + " and a work folder each"})
	}
	for _, c := range p.Remove {
		rec, err := LoadRecord(c)
		if err != nil {
			return nil, err
		}
		plan, err := PlanRemoval(c, RemoveCopy(rec, false))
		if err != nil {
			return nil, err
		}
		running(c, plan)
	}
	if len(p.Remove) > 0 {
		items = append(items, ReviewItem{Title: "Remove", Detail: strings.Join(p.Remove, ", ") + ", from GitHub too, with their work folders and the users setup created for them"})
	}
	if p.Rename != "" {
		plan, err := PlanRename(name, p.Rename)
		if err != nil {
			return nil, err
		}
		running(name, plan)
		items = append(items, ReviewItem{Title: "Rename", Detail: name + " becomes " + p.Rename + ", registered again under that name"})
	}
	if len(items) == 0 {
		items = []ReviewItem{{Title: "No change", Detail: name + " already takes that many jobs"}}
	}
	return append(jobs, items...), nil
}

// RemoveCopy is how lowering the number of jobs removes one copy.
func RemoveCopy(rec *Record, force bool) RemoveOptions {
	return RemoveOptions{Unregister: rec.Registered, DeleteWorkspace: true, DeleteUser: rec.Request.CreateUser, Force: force}
}

// numbered splits NAME-3 into NAME and 3; a name without a number is its own
// base with number 0.
func numbered(name string) (string, int) {
	i := strings.LastIndexByte(name, '-')
	if i > 0 && i+1 < len(name) && name[i+1] >= '1' && name[i+1] <= '9' {
		if n, err := strconv.Atoi(name[i+1:]); err == nil {
			return name[:i], n
		}
	}
	return name, 0
}

func isCopy(name string) bool {
	_, n := numbered(name)
	return n > 1
}

// sameJobs reports whether two runners take the same jobs: same target, group
// and labels.
func sameJobs(a, b *Record) bool {
	labels := func(r *Record) []string { return slices.Sorted(slices.Values(r.Request.Labels)) }
	return a.Request.Target == b.Request.Target && a.Request.Group == b.Request.Group && slices.Equal(labels(a), labels(b))
}
