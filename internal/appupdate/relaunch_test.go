package appupdate

import (
	"os"
	"os/exec"
	"testing"
	"time"
)

func TestRelaunchWaitsForTheReplacedProcess(t *testing.T) {
	cmd := exec.Command(os.Args[0], "-test.run=^$")
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	pid, ended := cmd.Process.Pid, make(chan struct{})
	go func() { _ = cmd.Wait(); close(ended) }()
	start := time.Now()
	waitForExit(pid, 20*time.Second)
	if time.Since(start) > 15*time.Second {
		t.Fatal("did not notice that the process ended")
	}
	<-ended

	start = time.Now()
	waitForExit(os.Getpid(), 200*time.Millisecond)
	if time.Since(start) < 200*time.Millisecond {
		t.Fatal("did not wait for a running process")
	}
	start = time.Now()
	for _, args := range [][]string{nil, {"--after"}, {"--after", "x"}, {"--after", "-1"}, {"other", "1"}} {
		WaitForReplaced(args)
	}
	if time.Since(start) > time.Second {
		t.Fatal("waited without a process to wait for")
	}
}
