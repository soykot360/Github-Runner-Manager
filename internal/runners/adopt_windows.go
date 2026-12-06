package runners

import (
	"errors"
	"fmt"
	"slices"
	"unsafe"

	"golang.org/x/sys/windows"
)

// removeForeignService removes the Windows service config.cmd installed.
func removeForeignService(h Host, dir, recorded string) (string, error) {
	if !foreignService.MatchString(recorded) {
		return "", fmt.Errorf("unexpected service name %q in %s\\.service", recorded, dir)
	}
	return "Removed its service " + recorded, h.RemoveService(recorded)
}

// protectRunnerKey encrypts a JIT runner's RSA key as the runner does when it
// saves one: DPAPI, machine scope. A plain key file fails to load on Windows.
func protectRunnerKey(key []byte) ([]byte, error) {
	if len(key) == 0 {
		return nil, errors.New("the runner key is empty")
	}
	in := windows.DataBlob{Size: uint32(len(key)), Data: &key[0]}
	var out windows.DataBlob
	if err := windows.CryptProtectData(&in, nil, nil, 0, nil, windows.CRYPTPROTECT_UI_FORBIDDEN|windows.CRYPTPROTECT_LOCAL_MACHINE, &out); err != nil {
		return nil, fmt.Errorf("encrypt the runner key: %w", err)
	}
	defer windows.LocalFree(windows.Handle(unsafe.Pointer(out.Data)))
	return slices.Clone(unsafe.Slice(out.Data, out.Size)), nil
}
