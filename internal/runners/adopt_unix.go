//go:build linux || darwin

package runners

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/user"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
)

// removeForeignService removes the service svc.sh installed for a runner
// folder: a systemd unit on Linux, a LaunchAgent of the folder's owner on macOS.
func removeForeignService(h Host, dir, recorded string) (string, error) {
	if runtime.GOOS == "linux" {
		unit := strings.TrimSuffix(recorded, ".service")
		if !foreignService.MatchString(unit) {
			return "", fmt.Errorf("unexpected service name %q in %s/.service", recorded, dir)
		}
		return "Removed its service " + unit, h.RemoveService(unit)
	}
	// macOS: .service holds the LaunchAgent plist path in the owner's home.
	info, err := os.Stat(dir)
	if err != nil {
		return "", err
	}
	owner, err := user.LookupId(strconv.Itoa(ownerOf(info)))
	if err != nil {
		return "", err
	}
	label := strings.TrimSuffix(filepath.Base(recorded), ".plist")
	plist := filepath.Join(owner.HomeDir, "Library", "LaunchAgents", label+".plist")
	if recorded != plist || !foreignService.MatchString(label) {
		return "", fmt.Errorf("unexpected service %q in %s/.service", recorded, dir)
	}
	_, _ = command(context.Background(), "/bin/launchctl", "bootout", "gui/"+owner.Uid+"/"+label)
	if err := os.Remove(plist); err != nil && !errors.Is(err, os.ErrNotExist) {
		return "", err
	}
	return "Removed its LaunchAgent " + label, nil
}

// protectRunnerKey is a no-op: the runner reads its key file as is here.
func protectRunnerKey(key []byte) ([]byte, error) { return key, nil }
