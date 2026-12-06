//go:build !windows

package appupdate

import (
	"context"
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"strings"
)

func compatibleHost(ctx context.Context) bool {
	switch runtime.GOOS {
	case "darwin":
		result, err := exec.CommandContext(ctx, "/usr/bin/sw_vers", "-productVersion").Output()
		if err != nil {
			return false
		}
		major, _, _ := strings.Cut(strings.TrimSpace(string(result)), ".")
		version, err := strconv.Atoi(major)
		return err == nil && version >= 26
	case "linux":
		data, err := os.ReadFile("/etc/os-release")
		if err != nil {
			return false
		}
		var id, version string
		for line := range strings.SplitSeq(string(data), "\n") {
			key, value, _ := strings.Cut(line, "=")
			switch key {
			case "ID":
				id = strings.Trim(value, `"'`)
			case "VERSION_ID":
				version = strings.Trim(value, `"'`)
			}
		}
		return id == "ubuntu" && version == "26.04"
	default:
		return false
	}
}

func installedProduct(product string) string { return product }

func heldOpen(error) bool { return false }
