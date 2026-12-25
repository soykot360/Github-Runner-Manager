package desktopbackend

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"reflect"
	"regexp"
	"strings"
	"syscall"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/appupdate"
	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
	"github.com/soykot360/Github-Runner-Manager/internal/noconsole"
	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

// Another computer is managed by running the ghrunner installed there through
// the person's own ssh: it answers one request on its standard input and
// exits. GitHub accounts stay here; at most a one-hour runner token is sent.

// remoteProtocol changes whenever hostCalls or its types change incompatibly.
const remoteProtocol = 2

// anyVersion calls work between any two versions, so an older computer can be
// brought up to date from here. Their arguments and results must not change.
var anyVersion = map[string]bool{"Version": true, "CheckAppUpdate": true, "InstallAppUpdate": true}

// maxRemoteLine bounds one message; a runner state backup is the largest.
const maxRemoteLine = 32 << 20

type remoteRequest struct {
	Version int               `json:"v"`
	Method  string            `json:"method"`
	Args    []json.RawMessage `json:"args"`
}

type remoteReply struct {
	Progress json.RawMessage `json:"progress,omitempty"`
	Result   json.RawMessage `json:"result,omitempty"`
	Error    string          `json:"error,omitempty"`
	Done     bool            `json:"done,omitempty"`
}

// hostCalls is everything another computer may be asked to do. Nothing here
// opens a GitHub account, runs a command or reads a file by path.
func (c *Console) hostCalls(product string) map[string]any {
	return map[string]any{
		"CheckAppUpdate": func(ctx context.Context, channel string) (appupdate.Result, error) {
			return appupdate.Check(ctx, buildinfo.Version, channel, product)
		},
		"InstallAppUpdate": func(ctx context.Context, channel, version, source, digest string) (appupdate.Result, error) {
			return installAppUpdate(ctx, product, channel, version, source, digest)
		},
		"Version": c.Version, "RunnerDefaults": c.RunnerDefaults, "PreviewRunner": c.PreviewRunner,
		"PlanRunnerControl": c.PlanRunnerControl, "PlanRunnerUpdate": c.PlanRunnerUpdate, "PlanRunnerRemoval": c.PlanRunnerRemoval,
		"PlanRunnerRename": c.PlanRunnerRename, "PlanRunnerScale": c.PlanRunnerScale, "PlanRunnerRegister": c.PlanRunnerRegister, "PlanRunnerClean": c.PlanRunnerClean,
		"ControlRunner": c.ControlRunner, "RepairRunner": c.RepairRunner, "UpdateRunner": c.UpdateRunner, "BulkRunners": c.BulkRunners, "CleanRunner": c.CleanRunner,
		"WhenIdle": func(ctx context.Context, id, method string, args []json.RawMessage) (json.RawMessage, error) {
			return invoke(c.whenIdle(ctx, id), c.hostCalls(product)[method], args)
		},
		"Register": func(ctx context.Context, name, token string, force bool) (*runners.Record, error) {
			return runners.RegisterHost(ctx, name, token, force, c.progress(name))
		},
		"RunnerLogs": c.RunnerLogs, "RunnerDependencies": c.RunnerDependencies, "InstallRunnerDependencies": c.InstallRunnerDependencies,
		"CloneRunnerRequest": c.CloneRunnerRequest, "Preflight": c.Preflight,
		"Inventory": runners.Inventory, "Health": runners.HostHealth, "Record": runners.LoadRecord,
		"BackupState": runners.BackupState, "RestoreState": runners.RestoreState, "CheckReconfigure": runners.CheckReconfigure,
		"AdoptRequest": func(folder string) (runners.Request, error) { return runners.AdoptRequest(folder, nil) },
		"Add": func(ctx context.Context, req runners.Request, token string) (*runners.Record, error) {
			return c.AddRunner(ctx, req, "", token)
		},
		"Remove": func(ctx context.Context, name string, opts runners.RemoveOptions, token string) (*runners.Record, error) {
			return c.RemoveRunner(ctx, name, opts, "", token)
		},
		"Rename": func(ctx context.Context, name string, want runners.Request, registration, removal string, force bool) (*runners.Record, error) {
			return runners.RenameHost(ctx, name, want, registration, removal, force, c.progress(name))
		},
		"Reconfigure": func(ctx context.Context, want runners.Request, force bool) (*runners.Record, error) {
			return runners.ReconfigureHost(ctx, want, force, c.progress(want.Name))
		},
	}
}

// ServeRemote answers one request from another computer's app. The caller
// closing the connection cancels the operation before its next step. product is
// the program that answers: cli or desktop.
func ServeRemote(ctx context.Context, product string, in io.Reader, out io.Writer) error {
	runners.Unattended, appupdate.Unattended = true, true
	// Writing after the connection dropped must fail, not end the process in
	// the middle of a change. Children still get the default.
	signal.Notify(make(chan os.Signal, 1), syscall.SIGPIPE)
	encoder := json.NewEncoder(out)
	reader := bufio.NewReaderSize(io.LimitReader(in, maxRemoteLine), 64<<10)
	line, err := reader.ReadBytes('\n')
	var req remoteRequest
	if err != nil || json.Unmarshal(line, &req) != nil {
		return errors.New("this command answers GitHub Runner Manager on another computer; it is not for direct use")
	}
	if req.Version != remoteProtocol && !anyVersion[req.Method] {
		return encoder.Encode(remoteReply{Done: true, Error: "the two computers have versions of GitHub Runner Manager that don't work together; update GitHub Runner Manager on both under Computers"})
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	go func() {
		_, _ = reader.ReadByte()
		cancel()
	}()
	c := &Console{emit: func(_ string, data any) {
		if raw, err := json.Marshal(data); err == nil {
			_ = encoder.Encode(remoteReply{Progress: raw})
		}
	}}
	result, err := invoke(ctx, c.hostCalls(product)[req.Method], req.Args)
	reply := remoteReply{Done: true, Result: result}
	if err != nil {
		reply.Error = err.Error()
	}
	return encoder.Encode(reply)
}

var (
	contextType = reflect.TypeFor[context.Context]()
	errorType   = reflect.TypeFor[error]()
)

// invoke calls one of hostCalls with JSON arguments.
func invoke(ctx context.Context, call any, args []json.RawMessage) (json.RawMessage, error) {
	if call == nil {
		return nil, errors.New("this version of GitHub Runner Manager cannot do that for another computer")
	}
	fn := reflect.ValueOf(call)
	var in []reflect.Value
	for i := range fn.Type().NumIn() {
		t := fn.Type().In(i)
		if t == contextType {
			in = append(in, reflect.ValueOf(ctx))
			continue
		}
		v := reflect.New(t)
		if len(args) == 0 || json.Unmarshal(args[0], v.Interface()) != nil {
			return nil, errors.New("invalid request from the other computer")
		}
		args = args[1:]
		in = append(in, v.Elem())
	}
	if len(args) != 0 {
		return nil, errors.New("invalid request from the other computer")
	}
	var result json.RawMessage
	var failure error
	for _, v := range fn.Call(in) {
		if v.Type() == errorType {
			failure, _ = v.Interface().(error)
			continue
		}
		data, err := json.Marshal(v.Interface())
		if err != nil {
			return nil, err
		}
		result = data
	}
	return result, failure
}

// computerAddress accepts a name from the SSH configuration, user@host, or
// ssh://user@host:port. It never starts with a dash, so ssh cannot read it as
// an option.
var computerAddress = regexp.MustCompile(`^(ssh://)?([A-Za-z0-9_][A-Za-z0-9._-]*@)?[A-Za-z0-9][A-Za-z0-9._-]*(:[0-9]{1,5})?$`)

func validComputer(address string) bool {
	return len(address) <= 255 && computerAddress.MatchString(address) &&
		(strings.HasPrefix(address, "ssh://") || !strings.Contains(address, ":"))
}

// remoteProgram finds ghrunner, or the Desktop, where a plain SSH session may
// not have it on its PATH. It is constant: nothing from the caller goes in.
const remoteProgram = `sh -c 'for p in ghrunner /usr/local/bin/ghrunner /opt/homebrew/bin/ghrunner "$HOME/.local/bin/ghrunner"; do command -v "$p" >/dev/null 2>&1 && exec "$p" remote; done; ` +
	`for p in ghrunner-desktop "/Applications/GitHub Runner Manager.app/Contents/MacOS/ghrunner-desktop"; do command -v "$p" >/dev/null 2>&1 && exec "$p" --remote; done; exit 127'`

// sshCommand is replaced in tests.
var sshCommand = func(ctx context.Context, computer, program string) *exec.Cmd {
	// BatchMode: there is no terminal here to ask for a password or a new host key.
	return exec.CommandContext(ctx, "ssh", "-T", "-o", "BatchMode=yes", "-o", "ConnectTimeout=10",
		"-o", "ServerAliveInterval=15", "-o", "ServerAliveCountMax=3",
		"-o", "ForwardAgent=no", "-o", "ForwardX11=no", "-o", "ClearAllForwardings=yes", "--", computer, program)
}

// callHost runs one of hostCalls on another computer and decodes its result.
// shortcut: every call opens its own SSH connection (0.4 to 1.5 s measured);
// keep one session per computer if that becomes noticeable.
func (c *Console) callHost(ctx context.Context, computer string, out any, method string, args ...any) error {
	if !validComputer(computer) {
		return errors.New("enter an SSH address such as laptop, user@host or ssh://user@host:2222")
	}
	req := remoteRequest{Version: remoteProtocol, Method: method, Args: []json.RawMessage{}}
	for _, a := range args {
		raw, err := json.Marshal(a)
		if err != nil {
			return err
		}
		req.Args = append(req.Args, raw)
	}
	if runners.Waits(ctx) {
		wrapped := []json.RawMessage{}
		for _, a := range []any{ctx.Value(waitID{}), method, req.Args} {
			raw, err := json.Marshal(a)
			if err != nil {
				return err
			}
			wrapped = append(wrapped, raw)
		}
		req.Method, req.Args = "WhenIdle", wrapped
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	cmd := sshCommand(ctx, computer, remoteProgram)
	cmd.WaitDelay = 5 * time.Second
	noconsole.Hide(cmd)
	var stderr bytes.Buffer
	cmd.Stderr = &limitedWriter{w: &stderr, left: 8 << 10}
	stdin, err := cmd.StdinPipe()
	if err != nil {
		return err
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		return err
	}
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("could not start ssh; install the OpenSSH client: %w", err)
	}
	writeErr := json.NewEncoder(stdin).Encode(req) // stays open: closing it cancels the operation
	scanner := bufio.NewScanner(stdout)
	scanner.Buffer(make([]byte, 64<<10), maxRemoteLine)
	for scanner.Scan() {
		var reply remoteReply
		if json.Unmarshal(scanner.Bytes(), &reply) != nil {
			continue // a greeting printed by the other computer's shell setup
		}
		if reply.Progress != nil && c.emit != nil {
			c.emit(ProgressEvent, reply.Progress)
		}
		if !reply.Done {
			continue
		}
		_ = stdin.Close()
		_ = cmd.Wait()
		var decodeErr error
		if out != nil && len(reply.Result) > 0 {
			decodeErr = json.Unmarshal(reply.Result, out)
		}
		if reply.Error != "" {
			return errors.New(reply.Error)
		}
		return decodeErr
	}
	readErr := scanner.Err()
	_ = stdin.Close()
	if readErr != nil {
		cancel()
	}
	err = cmd.Wait()
	if ctx.Err() != nil && readErr == nil {
		return context.Cause(ctx)
	}
	return connectionError(computer, stderr.String(), errors.Join(err, readErr, writeErr))
}

// connectionError explains the common ways an SSH connection fails.
func connectionError(computer, stderr string, err error) error {
	stderr = strings.TrimSpace(stderr)
	var exit *exec.ExitError
	switch {
	case errors.As(err, &exit) && exit.ExitCode() == 127:
		return fmt.Errorf("%s does not have GitHub Runner Manager; choose Check connection under Computers to install it there", computer)
	case strings.Contains(stderr, "unknown command"):
		return fmt.Errorf("the GitHub Runner Manager on %s is too old to be managed from here; choose Check connection under Computers to update it", computer)
	case strings.Contains(stderr, "REMOTE HOST IDENTIFICATION HAS CHANGED"):
		return fmt.Errorf("the SSH host key of %s changed; nothing was sent. Find out why before connecting again", computer)
	case strings.Contains(stderr, "Host key verification failed"):
		return fmt.Errorf("%s is not a known SSH host yet; run ssh %s once in a terminal and accept its key", computer, computer)
	case strings.Contains(stderr, "Permission denied"):
		return fmt.Errorf("%s refused the SSH sign-in; set up key-based sign-in so that ssh %s works in a terminal without a password", computer, computer)
	case stderr != "":
		return fmt.Errorf("could not work with %s over SSH: %s", computer, stderr)
	}
	return fmt.Errorf("the SSH connection to %s ended before it answered: %w", computer, err)
}

type limitedWriter struct {
	w    io.Writer
	left int
}

func (l *limitedWriter) Write(p []byte) (int, error) {
	n := min(len(p), l.left)
	l.left -= n
	_, _ = l.w.Write(p[:n])
	return len(p), nil
}

// installAppUpdate checks the release again on this computer and installs the
// one that was reviewed.
func installAppUpdate(ctx context.Context, product, channel, version, source, digest string) (appupdate.Result, error) {
	result, err := appupdate.Check(ctx, buildinfo.Version, channel, product)
	if err != nil {
		return result, err
	}
	if !result.MatchesReviewedUpdate(version, source, digest) {
		return result, errors.New("the available update changed; check for updates again before installing")
	}
	return appupdate.Install(ctx, result, product)
}

// OnComputer runs a window call on another computer instead of this one. Calls
// that involve a GitHub account do that part here, so the account never leaves.
func (c *Console) OnComputer(ctx context.Context, computer, method string, args []json.RawMessage) (any, error) {
	var req runners.Request
	var opts runners.RemoveOptions
	var name, to, account, token, removal, folder, passphrase, version, source, digest string
	var force, restore bool
	switch method {
	case "CheckUpdate", "InstallUpdate": // the release channel chosen here applies to every computer
		prefs, err := appupdate.ReadPreferences(ctx)
		if err != nil {
			return nil, err
		}
		var result appupdate.Result
		if method == "CheckUpdate" {
			err = c.callHost(ctx, computer, &result, "CheckAppUpdate", prefs.Channel)
		} else if err = decode(args, &version, &source, &digest); err == nil {
			err = c.callHost(ctx, computer, &result, "InstallAppUpdate", prefs.Channel, version, source, digest)
		}
		return result, err
	case "LocalRunners":
		if err := decode(args, &account); err != nil {
			return nil, err
		}
		return c.remoteInventory(ctx, computer, account)
	case "HostHealth":
		if err := decode(args, &account); err != nil {
			return nil, err
		}
		items, err := c.remoteInventory(ctx, computer, account)
		if err != nil {
			return nil, err
		}
		var h runners.Health
		err = c.callHost(ctx, computer, &h, "Health", items)
		return h, err
	case "AddRunner":
		if err := decode(args, &req, &account, &token); err != nil {
			return nil, err
		}
		if account != "" && (req.JIT || req.Adopt != "") {
			token = "" // neither registers now
		} else if account != "" && !c.registered(ctx, computer, req.Name) {
			var err error
			if token, err = mintToken(ctx, account, req.Target, false); err != nil {
				return nil, err
			}
		}
		var rec *runners.Record
		err := c.callHost(ctx, computer, &rec, "Add", req, token)
		return rec, err
	case "RemoveRunner":
		if err := decode(args, &name, &opts, &account, &token); err != nil {
			return nil, err
		}
		var rec *runners.Record
		if opts.Unregister && account != "" {
			err := c.callHost(ctx, computer, &rec, "Record", name)
			if err == nil && rec == nil {
				err = errIncomplete
			}
			if err == nil && rec.Registered {
				token, err = mintToken(ctx, account, rec.Request.Target, true)
			}
			if err != nil && (!opts.Force || ctx.Err() != nil) {
				return nil, err
			}
		}
		opts.Token = ""
		rec = nil
		if err := c.callHost(ctx, computer, &rec, "Remove", name, opts, token); err != nil {
			return rec, err
		}
		return deleteLeftOver(ctx, rec, opts, account), nil
	case "WhenIdle":
		var inner []json.RawMessage
		if err := decode(args, &token, &name, &inner); err != nil {
			return nil, err
		}
		return c.OnComputer(c.whenIdle(ctx, token), computer, name, inner)
	case "RegisterRunner":
		if err := decode(args, &name, &account, &token, &force); err != nil {
			return nil, err
		}
		var rec *runners.Record
		if account != "" {
			if err := c.callHost(ctx, computer, &rec, "Record", name); err != nil {
				return nil, err
			}
			if rec == nil {
				return nil, errIncomplete
			}
			var err error
			if token, err = mintToken(ctx, account, rec.Request.Target, false); err != nil {
				return nil, err
			}
			rec = nil
		}
		err := c.callHost(ctx, computer, &rec, "Register", name, token, force)
		return rec, err
	case "RenameRunner":
		if err := decode(args, &name, &to, &account, &token, &removal, &force); err != nil {
			return nil, err
		}
		var rec *runners.Record
		if err := c.callHost(ctx, computer, &rec, "Record", name); err != nil {
			return nil, err
		}
		if rec == nil {
			return nil, errIncomplete
		}
		want, registration, removal, err := prepareRename(ctx, rec, to, account, token, removal, force)
		if err != nil {
			return nil, err
		}
		rec = nil
		err = c.callHost(ctx, computer, &rec, "Rename", name, want, registration, removal, force)
		return rec, err
	case "ReconfigureRunner":
		if err := decode(args, &req, &account, &force); err != nil {
			return nil, err
		}
		var rec *runners.Record
		if err := c.callHost(ctx, computer, &rec, "CheckReconfigure", req); err != nil {
			return nil, err
		}
		if rec == nil {
			return nil, errIncomplete
		}
		if err := changeOnGitHub(ctx, rec, req, account); err != nil {
			return nil, err
		}
		err := c.callHost(ctx, computer, &rec, "Reconfigure", req, force)
		return rec, err
	case "AdoptRunnerRequest":
		if err := decode(args, &folder, &account); err != nil {
			return nil, err
		}
		if err := c.callHost(ctx, computer, &req, "AdoptRequest", folder); err != nil {
			return nil, err
		}
		return adoptCandidate(ctx, req, account)
	case "RunnerState":
		if err := decode(args, &passphrase, &restore); err != nil {
			return nil, err
		}
		return c.runnerState(ctx, passphrase, restore, func(ctx context.Context) (b runners.StateBackup, err error) {
			err = c.callHost(ctx, computer, &b, "BackupState")
			return b, err
		}, func(ctx context.Context, b runners.StateBackup) (r runners.RestoreReport, err error) {
			err = c.callHost(ctx, computer, &r, "RestoreState", b)
			return r, err
		})
	}
	if method == "Version" { // the connection check: a version that doesn't know --remote may never answer
		var cancel context.CancelFunc
		ctx, cancel = context.WithTimeoutCause(ctx, 30*time.Second, fmt.Errorf("%s did not answer in 30 seconds; check that GitHub Runner Manager there is up to date", computer))
		defer cancel()
	}
	forward := make([]any, len(args))
	for i, a := range args {
		forward[i] = a
	}
	var result json.RawMessage
	err := c.callHost(ctx, computer, &result, method, forward...)
	return result, err
}

func (c *Console) remoteInventory(ctx context.Context, computer, account string) ([]runners.Status, error) {
	items := []runners.Status{}
	if err := c.callHost(ctx, computer, &items, "Inventory"); err != nil {
		return nil, err
	}
	for _, item := range items {
		if item.Record == nil {
			return nil, errIncomplete
		}
	}
	return withGitHubState(ctx, items, account), nil
}

var errIncomplete = errors.New("the other computer sent an incomplete answer; update GitHub Runner Manager on both computers")

// registered tells whether a runner whose setup is resumed needs no new token.
func (c *Console) registered(ctx context.Context, computer, name string) bool {
	var rec *runners.Record
	return c.callHost(ctx, computer, &rec, "Record", name) == nil && rec != nil && rec.HasRegistration()
}

func mintToken(ctx context.Context, account string, t runners.Target, removal bool) (string, error) {
	source, err := tokenSource(ctx, account, "", t, removal)
	if err != nil {
		return "", err
	}
	return source(ctx)
}

// changeOnGitHub applies label and group changes with the account.
func changeOnGitHub(ctx context.Context, rec *runners.Record, want runners.Request, account string) error {
	if !runners.ChangesGitHub(rec, want) {
		return nil
	}
	if account == "" {
		return errors.New("changing labels or the group needs a connected account")
	}
	client, err := accountFor(ctx, account, firstNonEmpty(rec.Request.Target.Host, "github.com"))
	if err != nil {
		return err
	}
	return runners.ReconfigureOnGitHub(ctx, client, rec, want)
}

func decode(args []json.RawMessage, into ...any) error {
	if len(args) != len(into) {
		return errors.New("invalid request")
	}
	for i, a := range args {
		if err := json.Unmarshal(a, into[i]); err != nil {
			return errors.New("invalid request")
		}
	}
	return nil
}
