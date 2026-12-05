package runners

import "fmt"

// removeForeignService removes the Windows service config.cmd installed.
func removeForeignService(h Host, dir, recorded string) (string, error) {
	if !foreignService.MatchString(recorded) {
		return "", fmt.Errorf("unexpected service name %q in %s\\.service", recorded, dir)
	}
	return "Removed its service " + recorded, h.RemoveService(recorded)
}
