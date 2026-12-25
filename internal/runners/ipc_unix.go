//go:build linux || darwin

package runners

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"time"

	"golang.org/x/term"
)

// Call runs a privileged operation. Without root it asks the operating system
// to authorize the helper, then talks to it over a private Unix socket whose
// peer must be root. Progress receives step updates as they happen.
func Call(ctx context.Context, req HelperRequest, progress Progress) (HelperResult, error) {
	req.Wait, progress = req.Wait || Waits(ctx), followWait(ctx, progress)
	if os.Geteuid() == 0 {
		owner := 0
		if id, err := strconv.Atoi(os.Getenv("SUDO_UID")); err == nil {
			owner = id
		}
		return Dispatch(ctx, NativeHost(), req, owner, progress), nil
	}
	exe, err := os.Executable()
	if err == nil {
		exe, err = filepath.EvalSymlinks(exe)
	}
	if err != nil {
		return HelperResult{}, err
	}
	if err := trustedExecutable(exe, os.Getuid()); err != nil {
		return HelperResult{}, err
	}
	dir, err := os.MkdirTemp("", "ghrunner-helper-")
	if err != nil {
		return HelperResult{}, err
	}
	defer os.RemoveAll(dir)
	socket := filepath.Join(dir, "s")
	ln, err := net.Listen("unix", socket)
	if err != nil {
		return HelperResult{}, err
	}
	defer ln.Close()
	cmd, err := elevate(ctx, HelperCommand(exe, socket))
	if err != nil {
		return HelperResult{}, err
	}
	if err := cmd.Start(); err != nil {
		return HelperResult{}, fmt.Errorf("could not ask for administrator authorization: %w", err)
	}
	exited := make(chan error, 1)
	go func() { exited <- cmd.Wait() }()
	accepted := make(chan net.Conn, 1)
	go func() {
		if c, err := ln.Accept(); err == nil {
			accepted <- c
		}
	}()
	var conn net.Conn
	select {
	case conn = <-accepted:
	case err := <-exited:
		if Unattended {
			return HelperResult{}, errUnattended
		}
		return HelperResult{}, fmt.Errorf("administrator authorization was cancelled or failed: %v", err)
	case <-ctx.Done():
		_ = cmd.Process.Kill()
		return HelperResult{}, ctx.Err()
	case <-time.After(10 * time.Minute):
		_ = cmd.Process.Kill()
		return HelperResult{}, errors.New("timed out waiting for administrator authorization")
	}
	defer conn.Close()
	if uid, err := peerUID(conn.(*net.UnixConn)); err != nil || uid != 0 {
		return HelperResult{}, errors.New("the helper connection did not come from the administrator process; nothing was changed")
	}
	stop := context.AfterFunc(ctx, func() { _ = conn.Close() })
	defer stop()
	req.Version = helperProtocol
	result, err := exchange(conn, req, progress)
	<-exited
	return result, err
}

func elevate(ctx context.Context, args []string) (*exec.Cmd, error) {
	tty := term.IsTerminal(int(os.Stdin.Fd()))
	switch {
	case Unattended:
		return exec.CommandContext(ctx, "/usr/bin/sudo", append([]string{"-n", "--"}, args...)...), nil
	case tty:
		// -k: ask every time and never reuse or extend sudo's cached authorization.
		return exec.CommandContext(ctx, "/usr/bin/sudo", append([]string{"-k", "--"}, args...)...), nil
	case runtime.GOOS == "linux":
		if _, err := os.Stat("/usr/bin/pkexec"); err != nil {
			return nil, errors.New("this needs administrator rights: install polkit (pkexec) or run the command in a terminal")
		}
		return exec.CommandContext(ctx, "/usr/bin/pkexec", args...), nil
	default:
		script := "do shell script " + appleScriptString(shellQuote(args)) +
			" with prompt " + appleScriptString("GitHub Runner Manager needs to change runner services, users or folder access.") +
			" with administrator privileges"
		return exec.CommandContext(ctx, "/usr/bin/osascript", "-e", script), nil
	}
}

func shellQuote(args []string) string {
	out := ""
	for i, a := range args {
		if i > 0 {
			out += " "
		}
		out += "'" + strings.ReplaceAll(a, "'", `'\''`) + "'"
	}
	return out
}

func appleScriptString(s string) string {
	return `"` + strings.ReplaceAll(strings.ReplaceAll(s, `\`, `\\`), `"`, `\"`) + `"`
}

// Serve is the helper entry point. It runs as root, connects to the caller's
// socket, checks both identities and handles exactly one request.
func Serve(ctx context.Context, socket string) error {
	if os.Geteuid() != 0 {
		return errors.New("the runner helper must be started through administrator authorization")
	}
	owner, err := socketOwner(socket)
	if err != nil {
		return err
	}
	exe, err := os.Executable()
	if err == nil {
		exe, err = filepath.EvalSymlinks(exe)
	}
	if err != nil {
		return err
	}
	if err := trustedExecutable(exe, owner); err != nil {
		return err
	}
	for _, env := range []string{"PKEXEC_UID", "SUDO_UID"} {
		if v := os.Getenv(env); v != "" && v != strconv.Itoa(owner) {
			return errors.New("the authorizing user does not own the request socket")
		}
	}
	conn, err := net.DialTimeout("unix", socket, 10*time.Second)
	if err != nil {
		return err
	}
	defer conn.Close()
	if uid, err := peerUID(conn.(*net.UnixConn)); err != nil || uid != owner {
		return errors.New("the request socket is not served by its owner")
	}
	req, reader, err := readRequest(conn)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	go func() { // the caller closing the connection cancels the operation
		_, _ = reader.ReadByte()
		cancel()
	}()
	encoder := json.NewEncoder(conn)
	result := Dispatch(ctx, NativeHost(), req, owner, func(s Step) { _ = encoder.Encode(message{Step: &s}) })
	return encoder.Encode(message{Result: &result})
}

// readRequest reads one bounded request line, giving up on a caller that
// sends nothing, and checks its protocol version.
func readRequest(conn net.Conn) (HelperRequest, *bufio.Reader, error) {
	var req HelperRequest
	_ = conn.SetReadDeadline(time.Now().Add(30 * time.Second))
	reader := bufio.NewReaderSize(io.LimitReader(conn, maxRequest+1), maxRequest+1)
	line, err := reader.ReadSlice('\n')
	if err != nil {
		return req, nil, errors.New("invalid or oversized helper request")
	}
	_ = conn.SetReadDeadline(time.Time{})
	req, err = decodeRequest(line)
	return req, reader, err
}

func socketOwner(socket string) (int, error) {
	if !filepath.IsAbs(socket) || filepath.Clean(socket) != socket {
		return 0, errors.New("invalid helper socket path")
	}
	dir, err := os.Lstat(filepath.Dir(socket))
	if err != nil || !dir.IsDir() || dir.Mode().Perm()&0o077 != 0 {
		return 0, errors.New("the helper socket must be in a private folder")
	}
	info, err := os.Lstat(socket)
	if err != nil || info.Mode().Type() != fs.ModeSocket {
		return 0, errors.New("the helper socket is missing")
	}
	owner := ownerOf(info)
	if owner <= 0 || ownerOf(dir) != owner {
		return 0, errors.New("the helper socket has an unexpected owner")
	}
	return owner, nil
}

// trustedExecutable refuses administrator authorization for a binary another
// account could replace: the file and every folder above it must belong to root
// (on macOS, also to the person asking) and not be writable by others. It runs
// before asking and again in the helper. Code running as that same person can
// still replace a copy they own; see the threat model.
func trustedExecutable(exe string, user int) error {
	for p := exe; ; p = filepath.Dir(p) {
		info, err := os.Stat(p)
		if err != nil {
			return err
		}
		owner, group := ownerOf(info), -1
		if st, ok := info.Sys().(*syscall.Stat_t); ok {
			group = int(st.Gid)
		}
		mode := info.Mode()
		ownerOK := owner == 0 || (runtime.GOOS == "darwin" && owner == user)
		groupWritable := mode.Perm()&0o020 != 0 && !(runtime.GOOS == "darwin" && group == 80) // /Applications is admin-writable
		sticky := info.IsDir() && mode&os.ModeSticky != 0
		if !ownerOK || (!sticky && (groupWritable || mode.Perm()&0o002 != 0)) {
			return fmt.Errorf("refusing administrator authorization for %s: %s could be replaced by another account. Install the app where only administrators can change it", exe, p)
		}
		if p == "/" {
			return nil
		}
	}
}

// peerUID reads the kernel-verified user id of the other end of a Unix socket.
func peerUID(c *net.UnixConn) (int, error) {
	raw, err := c.SyscallConn()
	if err != nil {
		return -1, err
	}
	uid := -1
	var inner error
	if err := raw.Control(func(fd uintptr) { uid, inner = peerUIDOf(int(fd)) }); err != nil {
		return -1, err
	}
	return uid, inner
}
