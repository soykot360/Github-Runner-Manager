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
	StepRegister     = "register"
	StepService      = "service"
	StepVerify       = "verify"
)

var installSteps = []string{StepUser, StepDirectories, StepPackage, StepDependencies, StepFolders, StepDocker, StepRegister, StepService, StepVerify}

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
	UserCreated      bool           `json:"user_created"`
	WorkspaceCreated bool           `json:"workspace_created"`
	Grants           []AppliedGrant `json:"grants,omitempty"`
	DockerAdded      bool           `json:"docker_group_added,omitempty"`
	Registered       bool           `json:"registered"`
	Installed        bool           `json:"installed"`
	Version          string         `json:"runner_version,omitempty"`
	Steps            []Step         `json:"steps"`
	Updated          time.Time      `json:"updated"`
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
	if err := os.MkdirAll(Base, 0o755); err != nil {
		return err
	}
	if err := os.Chmod(Base, 0o755); err != nil { // also repairs a base made 0711 by an earlier build
		return err
	}
	if err := os.Mkdir(stateDir(), 0o711); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	return nil
}

// Journals live in state/<owner uid>/, readable only by that user and root, so
// runner jobs cannot list other runners. state/ itself is traverse-only.
func ownerDir(uid int) string { return filepath.Join(stateDir(), strconv.Itoa(uid)) }

// recordPath finds a runner's journal in any owner folder this process can
// read (all of them for root), else names the caller's own.
func recordPath(name string) string {
	if m, _ := filepath.Glob(filepath.Join(stateDir(), "*", name+".json")); len(m) > 0 {
		return m[0]
	}
	return filepath.Join(ownerDir(os.Geteuid()), name+".json")
}

// LoadRecord reads a runner journal. It holds no secrets, so its owner can
// read it without privileges; only the helper writes it.
func LoadRecord(name string) (*Record, error) {
	if !runnerName.MatchString(name) {
		return nil, errors.New("invalid runner name")
	}
	data, err := os.ReadFile(recordPath(name))
	if err != nil {
		return nil, err
	}
	var r Record
	if err := json.Unmarshal(data, &r); err != nil || r.Request.Name != name {
		return nil, errors.New("the runner journal for " + name + " is damaged; use repair")
	}
	return &r, nil
}

// List returns all managed runners, sorted by name.
func List() ([]*Record, error) {
	dir := ownerDir(os.Geteuid())
	if os.Geteuid() == 0 {
		dir = filepath.Join(stateDir(), "*")
	}
	matches, err := filepath.Glob(filepath.Join(dir, "*.json"))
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

// save writes the journal atomically. Only the helper (root) calls it.
func (r *Record) save() error {
	dir := ownerDir(r.Owner)
	if err := ensureStateDir(); err != nil {
		return err
	}
	if err := os.Mkdir(dir, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	if os.Geteuid() == 0 {
		if err := errors.Join(os.Chmod(stateDir(), 0o711), os.Chown(dir, r.Owner, -1), os.Chmod(dir, 0o700)); err != nil {
			return err
		}
	}
	r.Updated = time.Now().UTC()
	data, err := json.MarshalIndent(r, "", "  ")
	if err != nil {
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
	return os.Rename(tmp.Name(), filepath.Join(dir, r.Request.Name+".json"))
}

func (r *Record) delete() error {
	err := os.Remove(recordPath(r.Request.Name))
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return err
}

// lockRunner serializes operations on one runner across processes.
func lockRunner(name string) (func(), error) {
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
