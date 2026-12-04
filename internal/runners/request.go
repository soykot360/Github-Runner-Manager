package runners

import (
	"errors"
	"fmt"
	"path/filepath"
	"regexp"
	"strings"
)

// Base holds everything the manager installs. It has no spaces because the
// upstream runner scripts do not quote every path. Tests override it.
var Base = "/opt/github-runner-manager"

// Folder access levels for additional folder grants.
const (
	ReadOnly  = "read"
	ReadWrite = "write"
)

type FolderGrant struct {
	Path   string `json:"path"`
	Access string `json:"access"`
}

// Request describes one runner setup. Desktop and CLI build the same value and
// call Validate and Review on it before anything changes.
type Request struct {
	Target        Target        `json:"target"`
	Name          string        `json:"name"`
	Labels        []string      `json:"labels,omitempty"`
	Group         string        `json:"group,omitempty"`
	Ephemeral     bool          `json:"ephemeral,omitempty"`
	DisableUpdate bool          `json:"disable_update,omitempty"`
	User          string        `json:"user"`
	CreateUser    bool          `json:"create_user"`
	Workspace     string        `json:"workspace,omitempty"`
	Folders       []FolderGrant `json:"folders,omitempty"`
	Docker        bool          `json:"docker,omitempty"`
	StartAtBoot   bool          `json:"start_at_boot"`
}

var (
	runnerName = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$`)
	labelName  = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$`)
	userName   = regexp.MustCompile(`^[a-z_][a-z0-9_-]{0,30}$`)
	groupName  = regexp.MustCompile(`^[^,\x00-\x1f\x7f]{1,100}$`)
)

// builtinLabels are added by the runner itself and cannot be custom labels.
var builtinLabels = map[string]bool{"self-hosted": true, "linux": true, "macos": true, "windows": true, "x64": true, "arm64": true, "arm": true}

// DefaultUser is the dedicated account name suggested for a runner.
func DefaultUser(name string) string {
	u := "ghr-" + strings.ToLower(strings.NewReplacer(".", "-", "_", "-").Replace(name))
	if len(u) > 31 {
		u = u[:31]
	}
	return strings.TrimRight(u, "-")
}

// Validate applies the rules both Desktop and CLI enforce. Host facts (does the
// user exist, who owns a folder) are checked again by the helper.
func (r *Request) Validate() error {
	var problems []error
	if err := r.Target.Valid(); err != nil {
		problems = append(problems, err)
	}
	if !runnerName.MatchString(r.Name) {
		problems = append(problems, errors.New("runner name: use 1-64 letters, digits, '.', '_' or '-', starting with a letter or digit"))
	}
	seen := map[string]bool{}
	for _, l := range r.Labels {
		key := strings.ToLower(l)
		switch {
		case !labelName.MatchString(l):
			problems = append(problems, fmt.Errorf("label %q: use letters, digits, '.', '_' or '-'", l))
		case builtinLabels[key]:
			problems = append(problems, fmt.Errorf("label %q is added by the runner automatically", l))
		case seen[key]:
			problems = append(problems, fmt.Errorf("label %q is listed twice", l))
		}
		seen[key] = true
	}
	if len(r.Labels) > 100 {
		problems = append(problems, errors.New("a runner can have at most 100 custom labels"))
	}
	if r.Group != "" && (r.Target.Scope == "repo" || !groupName.MatchString(r.Group)) {
		problems = append(problems, errors.New("runner groups apply to organization and enterprise runners only"))
	}
	if !userName.MatchString(r.User) || r.User == "root" {
		problems = append(problems, errors.New("operating-system user: use 1-31 lowercase letters, digits, '_' or '-', not root"))
	}
	if r.Workspace != "" {
		if err := checkPathSyntax(r.Workspace); err != nil {
			problems = append(problems, fmt.Errorf("workspace: %w", err))
		}
	}
	paths := map[string]bool{}
	for _, f := range r.Folders {
		if err := checkPathSyntax(f.Path); err != nil {
			problems = append(problems, fmt.Errorf("folder %s: %w", f.Path, err))
		}
		if f.Access != ReadOnly && f.Access != ReadWrite {
			problems = append(problems, fmt.Errorf("folder %s: access must be read or write", f.Path))
		}
		if paths[f.Path] {
			problems = append(problems, fmt.Errorf("folder %s is listed twice", f.Path))
		}
		paths[f.Path] = true
	}
	if len(r.Folders) > 20 {
		problems = append(problems, errors.New("grant at most 20 additional folders"))
	}
	return errors.Join(problems...)
}

// systemRoots are never granted to a runner, including anything below them.
var systemRoots = []string{"/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/root", "/run", "/sbin", "/sys", "/usr", "/var", "/private", "/System", "/Library", "/Applications", "/Volumes/Recovery"}

func checkPathSyntax(p string) error {
	if !filepath.IsAbs(p) || filepath.Clean(p) != p || p == "/" || strings.ContainsAny(p, "\x00\n\r") {
		return errors.New("use an absolute, normalized path")
	}
	for _, root := range systemRoots {
		if p == root || strings.HasPrefix(p, root+"/") {
			return fmt.Errorf("system location %s cannot be granted", root)
		}
	}
	if p == Base || strings.HasPrefix(p, Base+"/") || strings.HasPrefix(Base, p+"/") {
		return errors.New("the runner manager's own files cannot be granted")
	}
	return nil
}

// Paths the helper creates for a runner.
func InstallDir(name string) string { return filepath.Join(Base, "runners", name) }
func DefaultWorkspace(name string) string {
	return filepath.Join(Base, "work", name)
}
func UserHome(user string) string { return filepath.Join(Base, "home", user) }

// WorkspaceFor returns the chosen or default workspace.
func (r *Request) WorkspaceFor() string {
	if r.Workspace != "" {
		return r.Workspace
	}
	return DefaultWorkspace(r.Name)
}

// ReviewItem is one line of the pre-apply review, shared by Desktop and CLI.
type ReviewItem struct {
	Title  string `json:"title"`
	Detail string `json:"detail"`
	Risk   string `json:"risk,omitempty"`
}

// Review lists every change the setup would make on GitHub and this machine.
func (r *Request) Review(goos string, credential string, deps []string) []ReviewItem {
	scope := map[string]string{"repo": "repository", "org": "organization", "enterprise": "enterprise"}[r.Target.Scope]
	labels := "default labels only"
	if len(r.Labels) > 0 {
		labels = "default labels plus " + strings.Join(r.Labels, ", ")
	}
	runner := fmt.Sprintf("%s, %s", r.Name, labels)
	if r.Group != "" {
		runner += ", group " + r.Group
	}
	if r.Ephemeral {
		runner += ", ephemeral (removed after one job)"
	}
	if r.DisableUpdate {
		runner += ", automatic runner updates off"
	}
	user := fmt.Sprintf("Use existing account %s", r.User)
	if r.CreateUser {
		user = fmt.Sprintf("Create %s: not an administrator, own group, home %s, no login shell", r.User, UserHome(r.User))
	}
	service := map[string]string{"linux": "systemd unit " + ServiceName(r.Name), "darwin": "launchd daemon " + ServiceName(r.Name)}[goos]
	boot := "starts at boot"
	if !r.StartAtBoot {
		boot = "does not start at boot"
	}
	items := []ReviewItem{
		{Title: "GitHub target", Detail: fmt.Sprintf("%s %s on %s, using a %s", scope, r.Target.Name, r.Target.Host, credential)},
		{Title: "Runner", Detail: runner},
		{Title: "Service", Detail: fmt.Sprintf("%s running as %s, %s; files in %s", service, r.User, boot, InstallDir(r.Name))},
		{Title: "Operating-system user", Detail: user},
		{Title: "Workspace", Detail: r.WorkspaceFor() + " (only " + r.User + " can open it)"},
	}
	folders := "None"
	if len(r.Folders) > 0 {
		var parts []string
		for _, f := range r.Folders {
			parts = append(parts, map[string]string{ReadOnly: "Read only: ", ReadWrite: "Read and write: "}[f.Access]+f.Path)
		}
		folders = strings.Join(parts, "; ") + ". Parent folders get traverse-only access where needed"
	}
	items = append(items, ReviewItem{Title: "Extra folders", Detail: folders})
	docker := ReviewItem{Title: "Docker", Detail: "No access"}
	if r.Docker {
		docker = ReviewItem{Title: "Docker", Detail: "Add " + r.User + " to the docker group", Risk: "Access to the Docker socket is equivalent to administrator access on this machine"}
	}
	items = append(items, docker)
	dep := "Nothing to install"
	if len(deps) > 0 {
		dep = "Install from the system package manager: " + strings.Join(deps, ", ")
	}
	return append(items, ReviewItem{Title: "Dependencies", Detail: dep})
}

// ServiceName is the systemd unit or launchd label of a managed runner.
func ServiceName(name string) string {
	return "io.github.soykot360.runner." + name
}
