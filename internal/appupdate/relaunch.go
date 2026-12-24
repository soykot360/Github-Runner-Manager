package appupdate

import (
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"syscall"
	"time"
)

// afterArg, followed by a process ID, starts Desktop once that process has
// ended. Only one Desktop runs at a time: a copy started earlier would hand
// over to the one it replaces and exit.
const afterArg = "--after"

func relaunchArgs() []string { return []string{afterArg, strconv.Itoa(os.Getpid())} }

// Relaunch starts Desktop from exe; it opens once this process has ended.
func Relaunch(exe string) error { return exec.Command(exe, relaunchArgs()...).Start() }

// WaitForReplaced waits for the process named by the arguments of a relaunch.
func WaitForReplaced(args []string) {
	if len(args) != 2 || args[0] != afterArg {
		return
	}
	if pid, err := strconv.Atoi(args[1]); err == nil && pid > 0 {
		waitForExit(pid, 15*time.Second)
	}
}

func waitForExit(pid int, limit time.Duration) {
	process, err := os.FindProcess(pid)
	if err != nil {
		return // it has ended
	}
	if runtime.GOOS == "windows" {
		done := make(chan struct{})
		go func() { _, _ = process.Wait(); close(done) }()
		select {
		case <-done:
		case <-time.After(limit):
		}
		return
	}
	for deadline := time.Now().Add(limit); time.Now().Before(deadline) && process.Signal(syscall.Signal(0)) == nil; {
		time.Sleep(50 * time.Millisecond)
	}
}
