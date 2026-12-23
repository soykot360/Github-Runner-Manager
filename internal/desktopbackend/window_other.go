//go:build !windows

package desktopbackend

import "os/exec"

func hideWindow(*exec.Cmd) {}
