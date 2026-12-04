package runners

import (
	"context"
	"errors"
)

// errHostUnsupported explains the Windows gap in both interfaces.
var errHostUnsupported = errors.New("setting up runners on this computer is not supported on Windows yet; GitHub-side actions still work, and the upstream config.cmd can configure Windows hosts")

// Account is an operating-system user that runs a runner.
type Account struct {
	Name   string `json:"name"`
	UID    int    `json:"uid"`
	GID    int    `json:"gid"`
	Groups []int  `json:"-"`
	Home   string `json:"home"`
	Admin  bool   `json:"admin"`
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
	// Grant adds an ACL for a on path: "read", "write" (recursive, inherited by
	// new files) or "traverse" (this folder only). Revoke removes only a's entry.
	Grant(path string, a Account, access string) error
	Revoke(path string, a Account, access string) error
	// CanAccess runs a check as a; mode is "read", "write" or "traverse".
	CanAccess(ctx context.Context, a Account, path, mode string) bool
	Docker() (DockerInfo, error)
	DockerGroup(a Account, add bool) (changed bool, err error)
	MissingDependencies() ([]string, error)
	InstallDependencies(ctx context.Context, packages []string) error
	Stage(ctx context.Context, dir string) error
	RunAs(ctx context.Context, a Account, dir string, env []string, name string, args ...string) (string, error)
	InstallService(r *Record, a Account) error
	RemoveService(name string) error
	ControlService(name, action string) error
	ServiceState(name string) (ServiceState, error)
	Busy(a Account) bool
	Logs(r *Record, lines int) (string, error)
}

// DockerInfo describes how Docker is installed, for the review and the UI.
type DockerInfo struct {
	Installed bool   `json:"installed"`
	Mode      string `json:"mode"`  // rootful, rootless, desktop or none
	Grant     string `json:"grant"` // what enabling Docker access changes
	Supported bool   `json:"supported"`
	Reason    string `json:"reason,omitempty"`
}
