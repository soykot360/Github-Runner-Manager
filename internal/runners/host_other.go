//go:build !linux && !darwin

package runners

import (
	"context"
	"io/fs"
)

// NativeHost returns the host implementation for this operating system.
func NativeHost() Host { return unsupportedHost{} }

type unsupportedHost struct{}

func ownerOf(fs.FileInfo) int { return -1 }

func (unsupportedHost) OS() string { return "windows" }
func (unsupportedHost) LookupUser(string) (Account, bool, error) {
	return Account{}, false, errHostUnsupported
}
func (unsupportedHost) CreateUser(string, string) (Account, error) {
	return Account{}, errHostUnsupported
}
func (unsupportedHost) DeleteUser(Account) error                       { return errHostUnsupported }
func (unsupportedHost) UserProblems(context.Context, Account) []string { return nil }
func (unsupportedHost) SnapshotACL(string, Account, bool) (ACLSnapshot, error) {
	return ACLSnapshot{}, errHostUnsupported
}
func (unsupportedHost) Grant(string, Account, string, ACLSnapshot) error { return errHostUnsupported }
func (unsupportedHost) RestoreACL(string, Account, ACLSnapshot) error    { return errHostUnsupported }
func (unsupportedHost) EnableRootless(context.Context, Account) (RootlessState, error) {
	return RootlessState{}, errHostUnsupported
}
func (unsupportedHost) DisableRootless(context.Context, Account, RootlessState) error {
	return errHostUnsupported
}
func (unsupportedHost) RestrictLogins(context.Context, []string) error         { return errHostUnsupported }
func (unsupportedHost) RestrictOutbound(context.Context, []int) error          { return errHostUnsupported }
func (unsupportedHost) Controls(context.Context, *Record, Account) []Isolation { return nil }
func (unsupportedHost) CanAccess(context.Context, Account, string, string) bool {
	return false
}
func (unsupportedHost) Docker() (DockerInfo, error) {
	return DockerInfo{Reason: errHostUnsupported.Error()}, nil
}
func (unsupportedHost) DockerGroup(Account, bool) (bool, error) { return false, errHostUnsupported }
func (unsupportedHost) MissingDependencies(*Request) ([]string, error) {
	return nil, errHostUnsupported
}
func (unsupportedHost) InstallDependencies(context.Context, []string) error {
	return errHostUnsupported
}
func (unsupportedHost) Stage(context.Context, string) error { return errHostUnsupported }
func (unsupportedHost) RunAs(context.Context, Account, string, []string, string, ...string) (string, error) {
	return "", errHostUnsupported
}
func (unsupportedHost) InstallService(*Record, Account) error { return errHostUnsupported }
func (unsupportedHost) RemoveService(string) error            { return errHostUnsupported }
func (unsupportedHost) ControlService(string, string) error   { return errHostUnsupported }
func (unsupportedHost) ServiceState(string) (ServiceState, error) {
	return ServiceState{}, errHostUnsupported
}
func (unsupportedHost) Busy(*Record, Account) (bool, error) { return false, nil }
func (unsupportedHost) Logs(*Record, int) (string, error)   { return "", errHostUnsupported }

func secureDir(string, Account, bool) error { return errHostUnsupported }
