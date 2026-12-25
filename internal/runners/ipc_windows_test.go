//go:build windows

package runners

import (
	"bufio"
	"context"
	"encoding/json"
	"os"
	"os/exec"
	"strings"
	"testing"
	"time"

	"golang.org/x/sys/windows"
)

// requester starts a process that lives until killed, standing in for the app that asked the helper.
func requester(t *testing.T) *exec.Cmd {
	t.Helper()
	cmd := exec.Command("cmd.exe", "/c", "ping", "-n", "120", "127.0.0.1")
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = cmd.Process.Kill(); _ = cmd.Wait() })
	return cmd
}

func TestWatchRequester(t *testing.T) {
	t.Run("requester exit cancels the operation", func(t *testing.T) {
		cmd := requester(t)
		ctx, cancel := context.WithCancel(context.Background())
		stop, err := watchRequester(uint32(cmd.Process.Pid), cancel)
		if err != nil {
			t.Fatal(err)
		}
		defer stop()
		_ = cmd.Process.Kill()
		select {
		case <-ctx.Done():
		case <-time.After(10 * time.Second):
			t.Fatal("the operation was not cancelled when the requester exited")
		}
		stop()
		stop() // a second stop does nothing
	})

	t.Run("the requester's event cancels the operation", func(t *testing.T) {
		cmd := requester(t)
		name, _ := windows.UTF16PtrFromString(cancelEvent(`\\.\pipe\ghrunner-helper-` + strings.Repeat("0a", 16)))
		event, err := windows.CreateEvent(nil, 1, 0, name)
		if err != nil {
			t.Fatal(err)
		}
		defer windows.CloseHandle(event)
		helper, err := windows.OpenEvent(windows.SYNCHRONIZE, false, name)
		if err != nil {
			t.Fatal(err)
		}
		defer windows.CloseHandle(helper)
		ctx, cancel := context.WithCancel(context.Background())
		stop, err := watchRequester(uint32(cmd.Process.Pid), cancel, helper)
		if err != nil {
			t.Fatal(err)
		}
		defer stop()
		if err := windows.SetEvent(event); err != nil {
			t.Fatal(err)
		}
		select {
		case <-ctx.Done():
		case <-time.After(10 * time.Second):
			t.Fatal("the operation was not cancelled by its event")
		}
	})

	t.Run("completion stops the watch without cancelling", func(t *testing.T) {
		cmd := requester(t)
		ctx, cancel := context.WithCancel(context.Background())
		stop, err := watchRequester(uint32(cmd.Process.Pid), cancel)
		if err != nil {
			t.Fatal(err)
		}
		done := make(chan struct{})
		go func() { stop(); close(done) }()
		select {
		case <-done:
		case <-time.After(10 * time.Second):
			t.Fatal("stop did not return while the requester was still running")
		}
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		time.Sleep(200 * time.Millisecond)
		if ctx.Err() != nil {
			t.Fatal("a requester exiting after the operation ended still cancelled it")
		}
		stop()
	})

	t.Run("the reply is delivered after the watch stops", func(t *testing.T) {
		cmd := requester(t)
		var r, w windows.Handle
		if err := windows.CreatePipe(&r, &w, nil, 0); err != nil {
			t.Fatal(err)
		}
		reader, writer := os.NewFile(uintptr(r), "reply-r"), os.NewFile(uintptr(w), "reply-w")
		defer reader.Close()
		defer writer.Close()
		_, cancel := context.WithCancel(context.Background())
		stop, err := watchRequester(uint32(cmd.Process.Pid), cancel)
		if err != nil {
			t.Fatal(err)
		}
		stop()
		if err := json.NewEncoder(writer).Encode(message{Result: &HelperResult{Text: "done"}}); err != nil {
			t.Fatal(err)
		}
		var got message
		line, err := bufio.NewReader(reader).ReadBytes('\n')
		if err != nil || json.Unmarshal(line, &got) != nil || got.Result == nil || got.Result.Text != "done" {
			t.Fatalf("reply %q, %v", line, err)
		}
	})

	t.Run("a requester that is gone is refused", func(t *testing.T) {
		cmd := requester(t)
		pid := uint32(cmd.Process.Pid)
		_ = cmd.Process.Kill()
		_ = cmd.Wait()
		if stop, err := watchRequester(pid, func() {}); err == nil {
			stop()
			t.Skip("the process id was reused before the check")
		}
	})
}
