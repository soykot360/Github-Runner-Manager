package desktopbackend

import (
	"os/exec"
	"syscall"
)

// hideWindow keeps ssh from flashing a console window.
func hideWindow(cmd *exec.Cmd) { cmd.SysProcAttr = &syscall.SysProcAttr{HideWindow: true} }
