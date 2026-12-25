//go:build windows

package runners

import (
	"bufio"
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"sync"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

var pipeName = regexp.MustCompile(`^\\\\\.\\pipe\\ghrunner-helper-[0-9a-f]{32}$`)

// Call runs a privileged operation. Without administrator rights it asks UAC
// to start this program as the helper, then talks to it over a named pipe
// that only this account and elevated administrators can open, and only
// after checking that the other end is the very process UAC started.
func Call(ctx context.Context, req HelperRequest, progress Progress) (HelperResult, error) {
	req.Wait, progress = req.Wait || Waits(ctx), followWait(ctx, progress)
	req.Version = helperProtocol
	if privileged() {
		return Dispatch(ctx, NativeHost(), req, currentOwner(), progress), nil
	}
	exe, err := os.Executable()
	if err == nil {
		exe, err = filepath.EvalSymlinks(exe)
	}
	if err != nil {
		return HelperResult{}, err
	}
	if err := trustedExecutable(exe, currentSID()); err != nil {
		return HelperResult{}, err
	}
	random := make([]byte, 16)
	if _, err := rand.Read(random); err != nil {
		return HelperResult{}, err
	}
	name := `\\.\pipe\ghrunner-helper-` + hex.EncodeToString(random)
	sd, err := windows.SecurityDescriptorFromString("D:P(A;;GA;;;" + currentSID() + ")(A;;GA;;;BA)(A;;GA;;;SY)")
	if err != nil {
		return HelperResult{}, err
	}
	sa := windows.SecurityAttributes{Length: uint32(unsafe.Sizeof(windows.SecurityAttributes{})), SecurityDescriptor: sd}
	n, _ := windows.UTF16PtrFromString(name)
	pipe, err := windows.CreateNamedPipe(n, windows.PIPE_ACCESS_DUPLEX|windows.FILE_FLAG_FIRST_PIPE_INSTANCE,
		windows.PIPE_TYPE_BYTE|windows.PIPE_READMODE_BYTE|windows.PIPE_WAIT|windows.PIPE_REJECT_REMOTE_CLIENTS, 1, 64<<10, 64<<10, 0, &sa)
	if err != nil {
		return HelperResult{}, err
	}
	conn := os.NewFile(uintptr(pipe), name)
	defer conn.Close()
	// This program may not end an elevated one, and ending it could leave a change
	// half done: the event asks the helper to stop before its next step.
	e, _ := windows.UTF16PtrFromString(cancelEvent(name))
	cancelled, err := windows.CreateEvent(&sa, 1, 0, e)
	if err != nil {
		return HelperResult{}, err
	}
	defer windows.CloseHandle(cancelled)

	args := HelperCommand(exe, name)[1:]
	for i, a := range args {
		args[i] = windows.EscapeArg(a)
	}
	process, err := runElevated(exe, strings.Join(args, " "))
	if err != nil {
		return HelperResult{}, err
	}
	defer windows.CloseHandle(process)
	helperPID, err := windows.GetProcessId(process)
	if err != nil {
		return HelperResult{}, err
	}

	connected := make(chan error, 1)
	go func() {
		err := windows.ConnectNamedPipe(pipe, nil)
		if errors.Is(err, windows.ERROR_PIPE_CONNECTED) {
			err = nil
		}
		connected <- err
	}()
	exited := make(chan struct{})
	go func() {
		_, _ = windows.WaitForSingleObject(process, windows.INFINITE)
		close(exited)
	}()
	unblock := func() { // a client of our own ends a pending ConnectNamedPipe
		if h, err := windows.CreateFile(n, windows.GENERIC_READ, 0, nil, windows.OPEN_EXISTING, 0, 0); err == nil {
			windows.CloseHandle(h)
		}
		<-connected
	}
	select {
	case err := <-connected:
		if err != nil {
			return HelperResult{}, err
		}
	case <-exited:
		unblock()
		return HelperResult{}, errors.New("administrator authorization was cancelled or failed; nothing was changed")
	case <-ctx.Done():
		_ = windows.TerminateProcess(process, 1)
		unblock()
		return HelperResult{}, ctx.Err()
	case <-time.After(10 * time.Minute):
		_ = windows.TerminateProcess(process, 1)
		unblock()
		return HelperResult{}, errors.New("timed out waiting for administrator authorization")
	}
	var client uint32
	if err := windows.GetNamedPipeClientProcessId(pipe, &client); err != nil || client != helperPID {
		_ = windows.TerminateProcess(process, 1)
		return HelperResult{}, errors.New("the helper connection did not come from the authorized process; nothing was changed")
	}
	stop := context.AfterFunc(ctx, func() { _ = windows.SetEvent(cancelled) })
	defer stop()
	result, err := exchange(conn, req, progress)
	<-exited
	return result, err
}

// cancelEvent names the event that goes with a helper pipe.
func cancelEvent(pipe string) string { return `Local\` + strings.TrimPrefix(pipe, `\\.\pipe\`) }

// Serve is the helper entry point. It runs elevated, connects to the
// requester's pipe and acts for the account that created the pipe.
func Serve(ctx context.Context, name string) error {
	if !privileged() {
		return errors.New("the runner helper must be started through administrator authorization")
	}
	if !pipeName.MatchString(name) {
		return errors.New("invalid helper pipe name")
	}
	exe, err := os.Executable()
	if err == nil {
		exe, err = filepath.EvalSymlinks(exe)
	}
	if err != nil {
		return err
	}
	n, _ := windows.UTF16PtrFromString(name)
	h, err := windows.CreateFile(n, windows.GENERIC_READ|windows.GENERIC_WRITE, 0, nil, windows.OPEN_EXISTING, 0, 0)
	if err != nil {
		return err
	}
	conn := os.NewFile(uintptr(h), name)
	defer conn.Close()
	var server uint32
	if err := windows.GetNamedPipeServerProcessId(h, &server); err != nil {
		return err
	}
	owner, err := processUser(server, exe)
	if err != nil {
		return err
	}
	if err := trustedExecutable(exe, owner); err != nil {
		return err
	}
	helperOwnerSID = owner
	reader := bufio.NewReaderSize(io.LimitReader(conn, maxRequest+1), maxRequest+1)
	line, err := reader.ReadSlice('\n')
	if err != nil {
		return errors.New("invalid or oversized helper request")
	}
	req, err := decodeRequest(line)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	e, _ := windows.UTF16PtrFromString(cancelEvent(name))
	cancelled, err := windows.OpenEvent(windows.SYNCHRONIZE, false, e)
	if err != nil {
		return err
	}
	defer windows.CloseHandle(cancelled)
	stop, err := watchRequester(server, cancel, cancelled)
	if err != nil {
		return err
	}
	defer stop()
	encoder := json.NewEncoder(conn)
	result := Dispatch(ctx, NativeHost(), req, currentOwner(), func(s Step) { _ = encoder.Encode(message{Step: &s}) })
	stop()
	return encoder.Encode(message{Result: &result})
}

// watchRequester calls cancel when the process pid exits, so a requester that
// quits cancels the operation, or when one of the events is set. It watches the process, not the pipe: on the
// synchronous pipe handle a pending read would hold back every write, and the
// reply could never be sent. stop ends the watch, waits for the watcher to
// return and only then closes its handles; calling it again does nothing.
func watchRequester(pid uint32, cancel context.CancelFunc, events ...windows.Handle) (stop func(), err error) {
	requester, err := windows.OpenProcess(windows.SYNCHRONIZE, false, pid)
	if err != nil {
		return nil, fmt.Errorf("watching the requesting process: %w", err)
	}
	done, err := windows.CreateEvent(nil, 1, 0, nil)
	if err != nil {
		_ = windows.CloseHandle(requester)
		return nil, err
	}
	exited := make(chan struct{})
	go func() {
		defer close(exited)
		if event, err := windows.WaitForMultipleObjects(append([]windows.Handle{requester, done}, events...), false, windows.INFINITE); err != nil || event != windows.WAIT_OBJECT_0+1 {
			cancel()
		}
	}()
	var once sync.Once
	return func() {
		once.Do(func() {
			_ = windows.SetEvent(done)
			<-exited
			_ = windows.CloseHandle(requester)
			_ = windows.CloseHandle(done)
		})
	}, nil
}

// processUser returns the account of the process that created the pipe,
// which must be this same program.
func processUser(pid uint32, exe string) (string, error) {
	p, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
	if err != nil {
		return "", err
	}
	defer windows.CloseHandle(p)
	var buf [windows.MAX_LONG_PATH]uint16
	size := uint32(len(buf))
	if err := windows.QueryFullProcessImageName(p, 0, &buf[0], &size); err != nil {
		return "", err
	}
	if image, err := filepath.EvalSymlinks(windows.UTF16ToString(buf[:size])); err != nil || !samePath(image, exe) {
		return "", errors.New("the request did not come from this application; nothing was changed")
	}
	var token windows.Token
	if err := windows.OpenProcessToken(p, windows.TOKEN_QUERY, &token); err != nil {
		return "", err
	}
	defer token.Close()
	u, err := token.GetTokenUser()
	if err != nil {
		return "", err
	}
	return u.User.Sid.String(), nil
}

// trustedExecutable refuses administrator authorization for a program that
// an account other than SYSTEM, Administrators, TrustedInstaller or the
// person asking could replace, or whose folder it could plant a DLL in. As on
// macOS, code running as that same person can still replace a copy they own
// (the default per-user install); see the threat model.
func trustedExecutable(exe, user string) error {
	check := func(p string, mask uint32) error {
		who, err := replaceableBy(p, mask, user)
		if err != nil {
			return err
		}
		if who != "" {
			return fmt.Errorf("refusing administrator authorization for %s: %s can be changed by another account (%s). Install the app where only you and administrators can change it", exe, p, who)
		}
		return nil
	}
	if err := check(exe, writeFileMask); err != nil {
		return err
	}
	if err := check(filepath.Dir(exe), writeOwnDirMask); err != nil {
		return err
	}
	for p := filepath.Dir(filepath.Dir(exe)); ; p = filepath.Dir(p) {
		if err := check(p, writeAncestorMask); err != nil {
			return err
		}
		if p == filepath.Dir(p) {
			return nil
		}
	}
}
