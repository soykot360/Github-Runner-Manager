//go:build !linux && !darwin

package runners

import (
	"context"
	"errors"
	"io/fs"
)

// errHostUnsupported explains the Windows gap in both interfaces.
var errHostUnsupported = errors.New("setting up runners on this computer is not supported on Windows yet; GitHub-side actions still work, and the upstream config.cmd can configure Windows hosts")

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
func (unsupportedHost) DeleteUser(Account) error             { return errHostUnsupported }
func (unsupportedHost) Grant(string, Account, string) error  { return errHostUnsupported }
func (unsupportedHost) Revoke(string, Account, string) error { return errHostUnsupported }
func (unsupportedHost) CanAccess(context.Context, Account, string, string) bool {
	return false
}
func (unsupportedHost) Docker() (DockerInfo, error) {
	return DockerInfo{Reason: errHostUnsupported.Error()}, nil
}
func (unsupportedHost) DockerGroup(Account, bool) (bool, error) { return false, errHostUnsupported }
func (unsupportedHost) MissingDependencies() ([]string, error)  { return nil, errHostUnsupported }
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
func (unsupportedHost) Busy(Account) bool                 { return false }
func (unsupportedHost) Logs(*Record, int) (string, error) { return "", errHostUnsupported }
