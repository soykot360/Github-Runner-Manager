package runners

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/gofrs/flock"
)

// Setup steps, in the order Install applies them.
const (
	StepUser         = "user"
	StepDirectories  = "directories"
	StepPackage      = "package"
	StepDependencies = "dependencies"
	StepFolders      = "folders"
	StepDocker       = "docker"
	StepIsolation    = "isolation"
	StepRegister     = "register"
	StepService      = "service"
	StepVerify       = "verify"
)

var installSteps = []string{StepUser, StepDirectories, StepPackage, StepDependencies, StepFolders, StepDocker, StepIsolation, StepRegister, StepService, StepVerify}

// Step statuses shown in the progress view.
const (
	Done      = "done"
	Failed    = "failed"
	Cancelled = "cancelled"
	Pending   = "pending"
	Running   = "running"
	Skipped   = "skipped"
)

type Step struct {
	Name   string `json:"name"`
	Status string `json:"status"`
	Detail string `json:"detail,omitempty"`
}

// AppliedGrant is a folder grant the manager added, with the parent folders
// that received traverse-only access so the runner can reach it.
type AppliedGrant struct {
	Path     string   `json:"path"`
	Access   string   `json:"access"`
	Traverse []string `json:"traverse,omitempty"`
}

// Record is the non-secret journal of one managed runner. It lists exactly what
// the manager created so retries resume and removal undoes only those changes.
type Record struct {
	Request          Request        `json:"request"`
	Owner            int            `json:"owner_uid"`
	OwnerSID         string         `json:"owner_sid,omitempty"` // Windows: the owner's SID; Owner holds its RID
	UserCreated      bool           `json:"user_created"`
	WorkspaceCreated bool           `json:"workspace_created"`
	Workspace        string         `json:"workspace,omitempty"` // resolved path, set by setup
	Grants           []AppliedGrant `json:"grants,omitempty"`
	DockerAdded      bool           `json:"docker_group_added,omitempty"`
	Rootless         *RootlessState `json:"rootless,omitempty"` // set once rootless Docker is set up; what to undo
	Controls         []Isolation    `json:"controls,omitempty"` // isolation controls found by the last check
	Registered       bool           `json:"registered"`
	Installed        bool           `json:"installed"`
	Version          string         `json:"runner_version,omitempty"`
	PreviousVersion  string         `json:"previous_runner_version,omitempty"` // kept beside the current one for rollback
	Steps            []Step         `json:"steps"`
	Updated          time.Time      `json:"updated"`

	removing bool // set while Remove runs, so shared policies leave this runner out
}

func (r *Record) step(name string) *Step {
	for i := range r.Steps {
		if r.Steps[i].Name == name {
			return &r.Steps[i]
		}
	}
	r.Steps = append(r.Steps, Step{Name: name, Status: Pending})
	return &r.Steps[len(r.Steps)-1]
}

// managed reports whether setup got far enough to run jobs: registered, or a
// JIT runner, which registers for each job.
func (r *Record) managed() bool { return r.Registered || r.Request.JIT }

// Complete reports whether every install step finished.
func (r *Record) Complete() bool {
	for _, name := range installSteps {
		if s := r.step(name); s.Status != Done && s.Status != Skipped {
			return false
		}
	}
	return true
}

func stateDir() string { return filepath.Join(Base, "state") }

// ensureStateDir creates Base readable by runner users (the runner refuses to
// start under an unlistable ancestor) and state/ as traverse-only.
func ensureStateDir() error {
	if err := secureBase(); err != nil {
		return err
	}
	if err := os.Mkdir(stateDir(), 0o711); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	return nil
}

// The authoritative journal lives in state/journal/, readable and writable only
// by root, because the helper acts on what it says. A copy for display goes to
// state/<owner uid>/, private to that user, so runner jobs cannot list other
// runners and nothing the owner edits there reaches the helper.
func journalDir() string      { return filepath.Join(stateDir(), "journal") }
func ownerDir(uid int) string { return filepath.Join(stateDir(), strconv.Itoa(uid)) }

// readDir is where this process reads journals: root reads only the
// authoritative copy; others read it when they can (tests), else their own copy.
func readDir() string {
	if privileged() {
		return journalDir()
	}
	if _, err := os.ReadDir(journalDir()); err == nil {
		return journalDir()
	}
	return ownerDir(currentOwner())
}

// LoadRecord reads a runner journal. It holds no secrets.
func LoadRecord(name string) (*Record, error) {
	if !runnerName.MatchString(name) {
		return nil, errors.New("invalid runner name")
	}
	data, err := os.ReadFile(filepath.Join(readDir(), name+".json"))
	if err != nil {
		return nil, err
	}
	var r Record
	if err := json.Unmarshal(data, &r); err != nil || r.Request.Name != name || r.Request.Validate() != nil {
		return nil, errors.New("the runner journal for " + name + " is damaged; remove the runner and set it up again")
	}
	return &r, nil
}

// List returns all managed runners, sorted by name.
func List() ([]*Record, error) {
	matches, err := filepath.Glob(filepath.Join(readDir(), "*.json"))
	if err != nil {
		return nil, err
	}
	records := []*Record{}
	for _, m := range matches {
		name, _ := strings.CutSuffix(filepath.Base(m), ".json")
		if r, err := LoadRecord(name); err == nil {
			records = append(records, r)
		}
	}
	sort.Slice(records, func(i, j int) bool { return records[i].Request.Name < records[j].Request.Name })
	return records, nil
}

// save writes the journal and the owner's copy atomically. Only the helper
// (root) calls it.
func (r *Record) save() error {
	if err := ensureStateDir(); err != nil {
		return err
	}
	r.Updated = time.Now().UTC()
	data, err := json.MarshalIndent(r, "", "  ")
	if err != nil {
		return err
	}
	if err := writeJournal(journalDir(), -1, r.Request.Name, data); err != nil {
		return err
	}
	return writeJournal(ownerDir(r.Owner), r.Owner, r.Request.Name, data)
}

// writeJournal replaces dir/name.json. CreateTemp never follows links and
// Rename replaces the entry itself, so an owner cannot redirect root's write.
func writeJournal(dir string, owner int, name string, data []byte) error {
	if err := os.Mkdir(dir, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	if err := secureJournalDir(dir, owner); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(dir, ".record-")
	if err != nil {
		return err
	}
	_, werr := tmp.Write(data)
	if err := errors.Join(werr, tmp.Chmod(0o644), tmp.Sync(), tmp.Close()); err != nil {
		_ = os.Remove(tmp.Name())
		return err
	}
	return os.Rename(tmp.Name(), filepath.Join(dir, name+".json"))
}

func (r *Record) delete() error {
	var errs []error
	for _, dir := range []string{journalDir(), ownerDir(r.Owner)} {
		if err := os.Remove(filepath.Join(dir, r.Request.Name+".json")); err != nil && !errors.Is(err, fs.ErrNotExist) {
			errs = append(errs, err)
		}
	}
	return errors.Join(errs...)
}

// lockRunner serializes operations on one runner across processes.
func lockRunner(name string) (func(), error) {
	if !runnerName.MatchString(name) {
		return nil, errors.New("invalid runner name")
	}
	if err := ensureStateDir(); err != nil {
		return nil, err
	}
	l := flock.New(filepath.Join(stateDir(), name+".lock"))
	ok, err := l.TryLock()
	if err != nil {
		return nil, err
	}
	if !ok {
		return nil, errors.New("another operation on runner " + name + " is in progress; wait for it to finish")
	}
	return func() { _ = l.Unlock() }, nil
}
