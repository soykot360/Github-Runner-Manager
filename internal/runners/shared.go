package runners

import (
	"context"
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"time"

	"github.com/gofrs/flock"
)

// Several runners may share one operating-system user, and with it the user
// itself, Docker access, folder grants and the login and outbound policies.
// Who needs a shared resource is read from the runner journals, so the answer
// survives crashes; changes to shared resources happen under one host lock.

// lockHost waits for other setup, repair and removal operations to finish.
func lockHost(ctx context.Context) (func(), error) { return waitLock(ctx, "host.lock") }

// waitLock takes the named lock in the state folder, waiting up to 30 minutes.
func waitLock(ctx context.Context, file string) (func(), error) {
	if err := ensureStateDir(); err != nil {
		return nil, err
	}
	l := flock.New(filepath.Join(stateDir(), file))
	if ok, err := l.TryLock(); err != nil || ok {
		return func() { _ = l.Unlock() }, err
	}
	wait, cancel := context.WithTimeout(ctx, 30*time.Minute)
	defer cancel()
	if ok, err := l.TryLockContext(wait, 250*time.Millisecond); err != nil || !ok {
		return nil, errors.Join(errors.New("another runner operation is still changing this computer; try again when it finishes"), err)
	}
	return func() { _ = l.Unlock() }, nil
}

// peers returns the other managed runners that run as the same user. It fails
// when any journal is unreadable, because that runner may be a peer.
func peers(rec *Record) ([]*Record, error) {
	all, err := ListStrict()
	if err != nil {
		return nil, err
	}
	var out []*Record
	for _, r := range all {
		if r.Request.User == rec.Request.User && r.Request.Name != rec.Request.Name && !r.removed() {
			out = append(out, r)
		}
	}
	return out, nil
}

// removed reports a runner whose removal finished but whose journal stays for
// a kept workspace: it no longer needs the user, grants or Docker access.
func (r *Record) removed() bool {
	for _, s := range r.Steps {
		if s.Name == "remove: runner files" {
			return !r.Installed && (s.Status == Done || s.Status == Skipped)
		}
	}
	return false
}

// neededByPeers reports whether another runner of the same user relies on the
// manager's access to path, as a grant or as a traversed parent.
func neededByPeers(others []*Record, path string) bool {
	for _, r := range others {
		for _, g := range r.Grants {
			if g.Path == path {
				return true
			}
			for _, t := range g.Traverse {
				if t == path {
					return true
				}
			}
		}
	}
	return false
}

// Priors are kept per user, not per runner: the first grant on a path records
// what the user had before, and the last runner to release it restores that.
func priorsDir() string             { return filepath.Join(journalDir(), "acl") }
func priorsPath(user string) string { return filepath.Join(priorsDir(), user+".json") }

func loadPriors(user string) (map[string]ACLSnapshot, error) {
	priors := map[string]ACLSnapshot{}
	data, err := os.ReadFile(priorsPath(user))
	if errors.Is(err, fs.ErrNotExist) {
		return priors, nil
	}
	if err != nil {
		return nil, err
	}
	if err := json.Unmarshal(data, &priors); err != nil {
		return nil, errors.New("the saved folder permissions for " + user + " are damaged; nothing was changed")
	}
	return priors, nil
}

func savePriors(user string, priors map[string]ACLSnapshot) error {
	if len(priors) == 0 {
		if err := os.Remove(priorsPath(user)); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		return nil
	}
	data, err := json.MarshalIndent(priors, "", "  ")
	if err != nil {
		return err
	}
	if err := ensureStateDir(); err != nil {
		return err
	}
	if err := os.Mkdir(journalDir(), 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	return writeJournal(priorsDir(), -1, user, data)
}

// grantPath records the user's existing access to path before the first
// change, then grants access while keeping that existing access.
func grantPath(h Host, a Account, path, access string) error {
	priors, err := loadPriors(a.Name)
	if err != nil {
		return err
	}
	prior, ok := priors[path]
	if !ok {
		if prior, err = h.SnapshotACL(path, a, access != "traverse"); err != nil {
			return err
		}
		prior = withoutManaged(prior, priors)
		priors[path] = prior
		if err := savePriors(a.Name, priors); err != nil { // saved before anything changes
			return err
		}
	}
	return h.Grant(path, a, access, prior)
}

// withoutManaged replaces entries under paths the manager already changed with
// what those paths had originally, so the manager's own access is never
// mistaken for access the user had before.
func withoutManaged(s ACLSnapshot, priors map[string]ACLSnapshot) ACLSnapshot {
	var kept []ACLRecord
	for _, f := range s.Files {
		if owner, ok := managedBy(f.Path, priors); ok {
			for _, orig := range owner.Files {
				if orig.Path == f.Path {
					kept = append(kept, orig)
				}
			}
			continue
		}
		kept = append(kept, f)
	}
	s.Files = kept
	return s
}

func managedBy(path string, priors map[string]ACLSnapshot) (ACLSnapshot, bool) {
	for p, snap := range priors {
		if samePath(path, p) || (snap.Recursive && within(path, p)) {
			return snap, true
		}
	}
	return ACLSnapshot{}, false
}

// releasePath restores the user's original access to path.
func releasePath(h Host, a Account, path string) error {
	priors, err := loadPriors(a.Name)
	if err != nil {
		return err
	}
	prior, ok := priors[path]
	if !ok {
		return nil // already restored
	}
	if err := h.RestoreACL(path, a, prior); err != nil {
		return err
	}
	delete(priors, path)
	return savePriors(a.Name, priors)
}

// Rights the manager adds to a runner user (on Windows, the right to run as a
// service) are recorded per user before the change, like priors, so the last
// runner of that user takes back exactly those and a right the user already
// had stays.
func rightsPath(user string) string { return filepath.Join(journalDir(), "rights", user+".json") }

func loadAddedRights(user string) ([]string, error) {
	var rights []string
	data, err := os.ReadFile(rightsPath(user))
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	if err := json.Unmarshal(data, &rights); err != nil {
		return nil, errors.New("the record of rights added to " + user + " is damaged; nothing was changed")
	}
	return rights, nil
}

func saveAddedRights(user string, rights []string) error {
	if len(rights) == 0 {
		if err := os.Remove(rightsPath(user)); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		return nil
	}
	data, err := json.Marshal(rights)
	if err != nil {
		return err
	}
	if err := ensureStateDir(); err != nil {
		return err
	}
	if err := os.Mkdir(journalDir(), 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	return writeJournal(filepath.Dir(rightsPath(user)), -1, user, data)
}

// noteAddedRight records that the manager is about to give user right.
func noteAddedRight(user, right string) error {
	rights, err := loadAddedRights(user)
	if err != nil || slices.Contains(rights, right) {
		return err
	}
	return saveAddedRights(user, append(rights, right))
}

// handOver gives a resource the removed runner created to a runner that still
// uses it, so the last user of the resource removes it.
func handOver(to *Record, change func(*Record)) error {
	change(to)
	return to.save()
}
