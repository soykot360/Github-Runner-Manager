// Package noconsole keeps commands started by the Desktop from flashing a console window.
package noconsole

import (
	"os/exec"
	"syscall"
)

// Hide runs cmd without a visible console: the Desktop has none for it to share.
func Hide(cmd *exec.Cmd) { cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true} }
