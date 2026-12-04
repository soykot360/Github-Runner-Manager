package runners

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"runtime"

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
	defer os.RemoveAll(staged)
	if err := os.Mkdir(staged, 0o700); err != nil {
		return rec, err
	}
	if err := h.Stage(ctx, staged, asset); err != nil {
		return rec, err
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
	case !rec.Registered || !rec.Installed:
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
		if err := os.Rename(filepath.Join(install, d), aside); err != nil {
			return undo(err)
		}
		if err := os.Rename(source(d), filepath.Join(install, d)); err != nil {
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
