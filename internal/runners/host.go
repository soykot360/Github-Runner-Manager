package runners

import (
	"context"
	"github.com/soykot360/Github-Runner-Manager/internal/runnerpkg"
)

// Account is an operating-system user that runs a runner.
type Account struct {
	Name   string `json:"name"`
	UID    int    `json:"uid"`
	GID    int    `json:"gid"`
	Groups []int  `json:"-"`
	Home   string `json:"home"`
	Admin  bool   `json:"admin"`
	SID    string `json:"sid,omitempty"` // Windows only; UID then holds the account's RID
}

// ServiceState is what the host reports about a runner service.
type ServiceState struct {
	Installed   bool `json:"installed"`
	Running     bool `json:"running"`
	StartAtBoot bool `json:"start_at_boot"`
	Busy        bool `json:"busy"` // a job process is running under the runner user
}

// Host performs native changes. Each supported OS implements it; tests use a
// fake. Every method runs inside the privileged helper except ServiceState and
// Busy, which also work without privileges.
type Host interface {
	OS() string
	LookupUser(name string) (Account, bool, error)
	CreateUser(name, home string) (Account, error)
	DeleteUser(a Account) error
	// UserProblems explains why an existing account cannot be a restricted
	// runner user (login shell, password, sudo rules). It changes nothing.
	UserProblems(ctx context.Context, a Account) []string
	// SnapshotACL records a's existing entries on path (and below it when
	// recursive) before the first grant, and refuses a grant that would widen
	// anyone else's effective access.
	SnapshotACL(path string, a Account, recursive bool) (ACLSnapshot, error)
	// Grant adds access for a: "read", "write" (recursive, inherited by new
	// files) or "traverse" (this folder only), keeping any access in prior.
	Grant(path string, a Account, access string, prior ACLSnapshot) error
	// RestoreACL removes a's entries on path and puts prior back; other
	// accounts' entries stay untouched.
	RestoreACL(path string, a Account, prior ACLSnapshot) error
	// CanAccess runs a check as a; mode is "read", "write" or "traverse".
	CanAccess(ctx context.Context, a Account, path, mode string) bool
	Docker() (DockerInfo, error)
	DockerGroup(a Account, add bool) (changed bool, err error)
	// EnableRootless sets up rootless Docker for a and reports what it changed
	// so DisableRootless can undo exactly that.
	EnableRootless(ctx context.Context, a Account) (RootlessState, error)
	DisableRootless(ctx context.Context, a Account, undo RootlessState) error
	// RestrictLogins makes SSH and SFTP refuse exactly these users; an empty
	// list removes the manager's SSH policy.
	RestrictLogins(ctx context.Context, users []string) error
	// RestrictOutbound limits these user IDs to DNS, HTTP and HTTPS; an empty
	// list removes the manager's firewall table.
	RestrictOutbound(ctx context.Context, uids []int) error
	// Controls reports which isolation controls are in force for a runner.
	Controls(ctx context.Context, r *Record, a Account) []Isolation
	MissingDependencies(req *Request) ([]string, error)
	InstallDependencies(ctx context.Context, packages []string) error
	// Stage downloads, verifies and unpacks asset into dir, private to root.
	Stage(ctx context.Context, dir string, asset runnerpkg.Asset) error
	RunAs(ctx context.Context, a Account, dir string, env []string, name string, args ...string) (string, error)
	InstallService(r *Record, a Account) error
	RemoveService(name string) error
	ControlService(name, action string) error
	ServiceState(name string) (ServiceState, error)
	// Busy reports whether this runner is running a job; an error means the
	// answer is unknown.
	Busy(r *Record, a Account) (bool, error)
	Logs(r *Record, lines int) (string, error)
	// ReleaseRights takes back the OS rights the manager recorded adding to a
	// (noteAddedRight); it runs when the last runner of a kept user goes.
	ReleaseRights(a Account) error
}

// ACLSnapshot holds an account's access before the manager changed a path:
// its entries and masks per file, and files that had no extended ACL.
type ACLSnapshot struct {
	Recursive bool        `json:"recursive"`
	Files     []ACLRecord `json:"files,omitempty"`
}

// ACLRecord is one file's prior state. Empty fields mean "none".
type ACLRecord struct {
	Path        string `json:"path"`
	Access      string `json:"access,omitempty"`       // the account's entry, e.g. r-x
	Default     string `json:"default,omitempty"`      // its default (inherited) entry
	Mask        string `json:"mask,omitempty"`         // access mask, when the file had one
	DefaultMask string `json:"default_mask,omitempty"` // default mask, when it had a default ACL
	HasDefault  bool   `json:"has_default,omitempty"`  // it had a default ACL
}

// RootlessState is what EnableRootless changed for an account.
type RootlessState struct {
	SubIDs string `json:"subids,omitempty"` // subordinate ID range it added, e.g. 200000-265535
	Linger bool   `json:"linger,omitempty"` // it turned on lingering
}

// Isolation is one isolation control: whether this platform offers it for the
// runner and whether it is in force. Available but not enforced is a failure.
type Isolation struct {
	Name      string `json:"name"`
	Available bool   `json:"available"`
	Enforced  bool   `json:"enforced"`
	Detail    string `json:"detail"`
}

// DockerInfo describes how Docker is installed, for the review and the UI.
type DockerInfo struct {
	Installed bool   `json:"installed"`
	Mode      string `json:"mode"`      // rootful, rootless, desktop or none
	Grant     string `json:"grant"`     // what enabling Docker access changes
	Supported bool   `json:"supported"` // rootful access can be granted
	Reason    string `json:"reason,omitempty"`
	// Rootless reports whether rootless Docker can be set up for a runner user.
	Rootless       bool   `json:"rootless"`
	RootlessReason string `json:"rootless_reason,omitempty"`
}
