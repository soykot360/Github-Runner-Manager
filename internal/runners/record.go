package runners

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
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

func recordPath(name string) string { return filepath.Join(stateDir(), name+".json") }

// LoadRecord reads a runner journal. It is readable without privileges because
// it holds no secrets; only the helper writes it.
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
	entries, err := os.ReadDir(stateDir())
	if errors.Is(err, fs.ErrNotExist) {
		return []*Record{}, nil
	}
	if err != nil {
		return nil, err
	}
	records := []*Record{}
	for _, e := range entries {
		name, ok := strings.CutSuffix(e.Name(), ".json")
		if !ok || e.IsDir() {
			continue
		}
		if r, err := LoadRecord(name); err == nil {
			records = append(records, r)
		}
	}
	sort.Slice(records, func(i, j int) bool { return records[i].Request.Name < records[j].Request.Name })
	return records, nil
}

// save writes the journal atomically. Only the helper (root) calls it.
func (r *Record) save() error {
	if err := os.MkdirAll(stateDir(), 0o755); err != nil {
		return err
	}
	r.Updated = time.Now().UTC()
	data, err := json.MarshalIndent(r, "", "  ")
	if err != nil {
		return err
	}
	tmp, err := os.CreateTemp(stateDir(), ".record-")
	if err != nil {
		return err
	}
	_, werr := tmp.Write(data)
	if err := errors.Join(werr, tmp.Chmod(0o644), tmp.Sync(), tmp.Close()); err != nil {
		_ = os.Remove(tmp.Name())
		return err
	}
	return os.Rename(tmp.Name(), recordPath(r.Request.Name))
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
	if err := os.MkdirAll(stateDir(), 0o755); err != nil {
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
