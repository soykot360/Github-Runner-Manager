//go:build !windows

// Package noconsole keeps commands started by the Desktop from flashing a console window.
package noconsole

import "os/exec"

// Hide does nothing: only Windows opens consoles for commands.
func Hide(*exec.Cmd) {}
