package runners

import (
	"context"
	"errors"
	"fmt"
	"hash/crc32"
	"io/fs"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"slices"
	"strings"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

// swapped are the runner folders an update replaces; the runner's
// registration (.runner, .credentials), _diag and _work stay where they are.
var swapped = []string{"bin", "externals"}

// releaseFor looks up a verified official package; tests replace it.
var releaseFor = func(ctx context.Context, version string) (runnerpkg.Asset, error) {
	return runnerpkg.Release(ctx, version, runtime.GOOS, runtime.GOARCH)
}

// UpdateRunner installs another official runner version beside the current
// one, swaps it in while the service is stopped and keeps the replaced
// version for RollbackRunner. version "" means the version this app pins.
func UpdateRunner(ctx context.Context, h Host, name, version string, owner int, force bool, progress Progress) (*Record, error) {
	rec, acct, unlock, err := lifecycleStart(ctx, h, name, owner, force, "updating stops its service")
	if err != nil {
		return nil, err
	}
	defer unlock()
	useProxy(&rec.Request)
	asset, err := releaseFor(ctx, version)
	if err != nil {
		return rec, err
	}
	target := asset.Version
	if target == "" {
		target = runnerpkg.Version
	}
	if target == rec.Version {
		return rec, nil
	}
	note(progress, "Download", "Downloading and verifying runner "+target)
	staged := filepath.Join(Base, "runners", "."+name+"-"+target)
	if err := os.RemoveAll(staged); err != nil {
		return rec, err
	}
	defer func() {
		_ = os.RemoveAll(staged)
		// Also after a failed update, whose staged links just went. A failed
		// prune only leaves unused files behind: report it, don't fail on it.
		if err := pruneSharedFiles(ctx); err != nil {
			note(progress, "Files", "Unused shared runner files stay until the next update or removal: "+err.Error())
		}
	}()
	if err := os.Mkdir(staged, 0o700); err != nil {
		return rec, err
	}
	if err := h.Stage(ctx, staged, asset); err != nil {
		return rec, err
	}
	if sharePackages {
		if err := shareRunnerFiles(ctx, staged, target); err != nil {
			return rec, err
		}
	}
	if err := handOverTree(staged, acct); err != nil {
		return rec, err
	}
	return rec, swapVersions(h, rec, acct, staged, target, progress)
}

// RollbackRunner swaps the previous runner version back in.
func RollbackRunner(ctx context.Context, h Host, name string, owner int, force bool, progress Progress) (*Record, error) {
	rec, acct, unlock, err := lifecycleStart(ctx, h, name, owner, force, "rolling back stops its service")
	if err != nil {
		return nil, err
	}
	defer unlock()
	if rec.PreviousVersion == "" {
		return rec, errors.New("there is no earlier runner version to go back to")
	}
	return rec, swapVersions(h, rec, acct, "", rec.PreviousVersion, progress)
}

func lifecycleStart(ctx context.Context, h Host, name string, owner int, force bool, why string) (*Record, Account, func(), error) {
	unlock, err := lockRunner(name)
	if err != nil {
		return nil, Account{}, nil, err
	}
	fail := func(err error) (*Record, Account, func(), error) { unlock(); return nil, Account{}, nil, err }
	rec, err := LoadRecord(name)
	switch {
	case err != nil:
		return fail(err)
	case owner != 0 && rec.Owner != owner:
		return fail(fmt.Errorf("runner %s belongs to another user of this computer", name))
	case !rec.managed() || !rec.Installed:
		return fail(errors.New("finish setting up this runner first"))
	}
	acct, ok, err := h.LookupUser(rec.Request.User)
	if err != nil || !ok {
		return fail(errors.Join(err, fmt.Errorf("user %s no longer exists", rec.Request.User)))
	}
	if err := guardJob(h, rec, force, why); err != nil {
		return fail(err)
	}
	return rec, acct, unlock, nil
}

func note(progress Progress, name, detail string) {
	if progress != nil {
		progress(Step{Name: name, Status: Running, Detail: detail})
	}
}

// swapVersions moves the current bin and externals aside as <dir>.<version>
// and puts in either a staged copy or the kept <dir>.<target>. Renames never
// follow links, and the install folder's parent is root's, so a job cannot
// redirect them. A failure puts the current version back.
// renameSettled retries a denied move for a while on Windows, where the
// processes of a service that just stopped can keep its files open for some
// seconds, and moving their folder is then denied.
func renameSettled(from, to string) error {
	deadline := time.Now().Add(30 * time.Second)
	for {
		err := os.Rename(from, to)
		if err == nil || runtime.GOOS != "windows" || !errors.Is(err, fs.ErrPermission) || time.Now().After(deadline) {
			return err
		}
		time.Sleep(time.Second)
	}
}

// settleVersion undoes the links GitHub's own update leaves behind: bin and
// externals then point to bin.VERSION by absolute path, which breaks when the
// folder moves or that version is cleaned up. It returns the version they
// pointed to, or "" when they are plain folders. The service must be stopped.
func settleVersion(install string) (string, error) {
	version := ""
	for _, d := range swapped {
		link := filepath.Join(install, d)
		target, err := os.Readlink(link)
		if err != nil {
			continue // a folder, or not there yet
		}
		v, ok := strings.CutPrefix(filepath.Base(target), d+".")
		if !ok || filepath.Dir(target) != filepath.Clean(install) {
			return "", fmt.Errorf("%s points to %s, outside what a runner update creates; repair it by hand first", link, target)
		}
		if err := os.Remove(link); err != nil {
			return "", err
		}
		if err := renameSettled(target, link); err != nil {
			return "", errors.Join(err, os.Symlink(target, link))
		}
		version = v
	}
	return version, nil
}

func swapVersions(h Host, rec *Record, acct Account, staged, target string, progress Progress) error {
	install := InstallDir(rec.Request.Name)
	current := rec.Version
	source := func(d string) string {
		if staged != "" {
			return filepath.Join(staged, d)
		}
		return filepath.Join(install, d+"."+target)
	}
	for _, d := range swapped {
		if _, err := os.Lstat(source(d)); err != nil {
			return fmt.Errorf("runner %s files are missing (%s): %w", target, d, err)
		}
	}
	note(progress, "Service", "Stopping the runner service")
	if err := h.ControlService(ServiceName(rec.Request.Name), "stop"); err != nil {
		return err
	}
	updated, err := settleVersion(install) // the runner may have updated itself since
	if err != nil {
		return errors.Join(err, h.ControlService(ServiceName(rec.Request.Name), "start"))
	}
	current = firstSet(updated, current)
	var moved []string
	undo := func(cause error) error {
		for _, d := range moved {
			_ = os.Rename(filepath.Join(install, d), source(d))
			_ = os.Rename(filepath.Join(install, d+"."+current), filepath.Join(install, d))
		}
		return errors.Join(cause, h.ControlService(ServiceName(rec.Request.Name), "start"))
	}
	note(progress, "Files", "Switching runner "+current+" to "+target)
	for _, d := range swapped {
		aside := filepath.Join(install, d+"."+current)
		if err := os.RemoveAll(aside); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return undo(err)
		}
		if err := renameSettled(filepath.Join(install, d), aside); err != nil {
			return undo(err)
		}
		if err := renameSettled(source(d), filepath.Join(install, d)); err != nil {
			_ = os.Rename(aside, filepath.Join(install, d))
			return undo(err)
		}
		moved = append(moved, d)
	}
	rec.PreviousVersion, rec.Version = current, target
	note(progress, "Service", "Starting runner "+target)
	if err := h.InstallService(rec, acct); err != nil {
		rec.PreviousVersion, rec.Version = target, current
		return undo(err)
	}
	// Only one earlier version is kept; older copies are removed.
	for _, d := range swapped {
		matches, _ := filepath.Glob(filepath.Join(install, d+".*"))
		for _, m := range matches {
			if filepath.Base(m) != d+"."+current {
				_ = os.RemoveAll(m)
			}
		}
	}
	return rec.save()
}

// PlanUpdate describes an update or rollback without changing anything.
// version "latest" asks GitHub for the newest release.
func PlanUpdate(ctx context.Context, name, version string, rollback bool) ([]ReviewItem, error) {
	rec, err := LoadRecord(name)
	if err != nil {
		return nil, err
	}
	if rollback {
		if rec.PreviousVersion == "" {
			return nil, errors.New("there is no earlier runner version to go back to")
		}
		return []ReviewItem{
			{Title: "Runner version", Detail: rec.Version + " → " + rec.PreviousVersion + " (kept beside the current one; no download)"},
			{Title: "Service", Detail: "Stopped, switched and started again; refused while a job runs unless forced", Risk: "Forcing cancels a running job"},
		}, nil
	}
	if version == "latest" {
		if version, err = runnerpkg.Latest(ctx); err != nil {
			return nil, err
		}
	}
	asset, err := releaseFor(ctx, version)
	if err != nil {
		return nil, err
	}
	target, source := asset.Version, "SHA-256 published in the actions/runner release notes, read from GitHub over HTTPS"
	if target == "" {
		target, source = runnerpkg.Version, "SHA-256 pinned in this application"
	}
	items := []ReviewItem{
		{Title: "Runner version", Detail: firstSet(rec.Version, "unknown") + " → " + target},
		{Title: "Package", Detail: asset.Name + ", verified by " + source},
		{Title: "Service", Detail: "Stopped, switched and started again; refused while a job runs unless forced", Risk: "Forcing cancels a running job"},
		{Title: "Rollback", Detail: "Version " + firstSet(rec.Version, "unknown") + " stays beside the new one until the next update"},
	}
	if !rec.Request.DisableUpdate {
		items = append(items, ReviewItem{Title: "Automatic updates", Detail: "On: GitHub's runner may update itself again later. Turn them off to keep this version pinned"})
	}
	return items, nil
}

// reconfigurable lists the settings that change without a new registration.
func withMutable(r Request, from Request) Request {
	r.Folders, r.Docker, r.DockerRootful, r.StartAtBoot, r.Outbound, r.Labels, r.Group, r.Env, r.CPUPercent, r.MemoryMB =
		from.Folders, from.Docker, from.DockerRootful, from.StartAtBoot, from.Outbound, from.Labels, from.Group, from.Env, from.CPUPercent, from.MemoryMB
	return r
}

// Reconfigure changes a runner's shared folders, Docker access, start at boot,
// outbound limit, labels and group in place. Access and Docker it no longer
// asks for are undone as removal would undo them; then the host steps run
// again with the new settings. Labels and group on GitHub are changed by the
// caller; this keeps the journal in step.
func Reconfigure(ctx context.Context, h Host, want Request, owner int, force bool, progress Progress) (*Record, error) {
	if err := errors.Join(want.Validate(), limitsSupported(h.OS(), &want)); err != nil {
		return nil, err
	}
	rec, acct, unlock, err := lifecycleStart(ctx, h, want.Name, owner, force, "reconfiguring restarts its service")
	if err != nil {
		return nil, err
	}
	defer unlock()
	unlockHost, err := lockHost(ctx)
	if err != nil {
		return nil, err
	}
	defer unlockHost()
	old := rec.Request
	if !reflect.DeepEqual(withMutable(want, old), old) {
		return nil, errors.New("only shared folders, Docker, start at boot, the outbound limit, labels, group, variables and limits change in place; to change the user, workspace, profile or registration settings, clone the runner or set it up again")
	}

	if !reflect.DeepEqual(old.Folders, want.Folders) {
		var workspace, granted []AppliedGrant
		for _, g := range rec.Grants {
			if g.Access == "workspace" {
				workspace = append(workspace, g)
			} else {
				granted = append(granted, g)
			}
		}
		rec.Grants = granted
		detail, err := releaseGrants(h, rec, acct)
		rec.Grants = append(workspace, rec.Grants...)
		if err := errors.Join(err, rec.save()); err != nil {
			return rec, fmt.Errorf("restoring the folder access it no longer needs: %w", err)
		}
		note(progress, StepFolders, detail)
	}
	if old.Docker && (!want.Docker || want.DockerRootful != old.DockerRootful) {
		detail, err := removeDocker(ctx, h, rec, acct, true)
		if err != nil && !errors.Is(err, errSkip) {
			return rec, errors.Join(fmt.Errorf("removing Docker access: %w", err), rec.save())
		}
		note(progress, StepDocker, detail)
	}
	rec.Request = want
	for _, s := range []string{StepUser, StepDirectories, StepFolders, StepDocker, StepIsolation, StepService, StepVerify} {
		rec.step(s).Status = Pending // a step skipped before may apply now
	}
	if err := rec.save(); err != nil {
		return rec, err
	}
	return rec, finish(rec, run(ctx, rec, installSteps, progress, func(step string) (string, error) {
		return installStep(ctx, h, rec, step, "")
	}))
}

// CloneRequest copies a managed runner's settings for a new runner. A user
// created for the source alone is replaced by one for the clone; a shared
// user stays shared. The clone gets its own default workspace.
func CloneRequest(source, name string) (Request, error) {
	rec, err := LoadRecord(source)
	if err != nil {
		return Request{}, err
	}
	if _, err := LoadRecord(name); err == nil {
		return Request{}, fmt.Errorf("a runner named %s is already managed here", name)
	}
	req := rec.Request
	req.Name, req.Workspace = name, ""
	req.Folders = slices.Clone(req.Folders)
	req.Labels = slices.Clone(req.Labels)
	if req.CreateUser && req.User == DefaultUser(firstSet(rec.UserFor, source)) {
		own := req.User
		req.User = DefaultUser(name)
		if req.User == own { // long names are cut to the same user name
			req.User = fmt.Sprintf("%s-%06x", strings.TrimRight(req.User[:min(24, len(req.User))], "-"), crc32.ChecksumIEEE([]byte(name))&0xffffff)
		}
	} else {
		req.CreateUser = false // the source's setup already made it
	}
	return req, req.Validate()
}
