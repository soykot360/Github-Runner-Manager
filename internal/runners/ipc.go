package runners

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"strings"
)

// HelperRequest is the only input the privileged helper accepts. Each field is
// typed and validated again inside the helper; there is no command or path
// field a caller could use to run arbitrary programs or write arbitrary files.
type HelperRequest struct {
	Version int             `json:"v"`  // helperProtocol; a mismatched helper refuses the request
	Op      string          `json:"op"` // install, repair, rename, register, clean, remove, control, logs, deps
	Request *Request        `json:"request,omitempty"`
	Token   string          `json:"token,omitempty"`
	Name    string          `json:"name,omitempty"`
	Action  string          `json:"action,omitempty"`
	Force   bool            `json:"force,omitempty"`
	Wait    bool            `json:"wait,omitempty"` // first wait for the running job to finish
	Remove  *RemoveOptions  `json:"remove,omitempty"`
	Lines   int             `json:"lines,omitempty"`
	Runner  string          `json:"runner_version,omitempty"` // update: the official version to install
	Role    string          `json:"role,omitempty"`           // access: admin, operator, auditor or viewer
	Kind    string          `json:"kind,omitempty"`           // access: user or group
	Backup  *StateBackup    `json:"backup,omitempty"`         // restore: the backup to bring back
	Tool    *ToolRequest    `json:"toolchain,omitempty"`      // toolchain, toolchain-all
	Batch   []HelperRequest `json:"batch,omitempty"`          // batch: run these in order under one authorization
}

// HelperResult is the helper's final answer.
type HelperResult struct {
	Record  *Record        `json:"record,omitempty"`
	Text    string         `json:"text,omitempty"`
	Error   string         `json:"error,omitempty"`
	Results []HelperResult `json:"results,omitempty"` // batch: one per request, in order

	busy bool // refused because a job is running
}

type message struct {
	Step   *Step         `json:"step,omitempty"`
	Result *HelperResult `json:"result,omitempty"`
}

// helperProtocol changes whenever HelperRequest or the helper's checks change.
const helperProtocol = 8

// maxRequest bounds a helper request. Most are a few kilobytes; a runner
// state restore carries the whole backup (at most MaxStateBackup).
const maxRequest = 16 << 20

// HelperCommand builds the command line that starts this binary as the helper.
// The CLI and Desktop entry points each set it to their own hidden flag.
var HelperCommand = func(exe, socket string) []string { return []string{exe, "helper", "--socket", socket} }

// Unattended is set when another computer runs this process over SSH: nobody
// is here to answer an authorization prompt, so it needs root or sudo rights
// that ask for no password.
var Unattended bool

var errUnattended = errors.New("this needs administrator rights on that computer: connect as root, or let the account run sudo without a password")

func exchange(conn io.ReadWriter, req HelperRequest, progress Progress) (HelperResult, error) {
	if err := json.NewEncoder(conn).Encode(req); err != nil {
		return HelperResult{}, err
	}
	scanner := bufio.NewScanner(conn)
	scanner.Buffer(make([]byte, 64<<10), 32<<20)
	for scanner.Scan() {
		var m message
		if err := json.Unmarshal(scanner.Bytes(), &m); err != nil {
			return HelperResult{}, errors.New("the helper sent an invalid reply")
		}
		if m.Step != nil && progress != nil {
			progress(*m.Step)
		}
		if m.Result != nil {
			return *m.Result, nil
		}
	}
	return HelperResult{}, errors.New("the helper stopped before finishing; check the runner and retry")
}

// decodeRequest parses one request line and checks its protocol version.
func decodeRequest(line []byte) (HelperRequest, error) {
	var req HelperRequest
	if err := json.Unmarshal(line, &req); err != nil {
		return req, errors.New("invalid helper request")
	}
	if req.Version != helperProtocol {
		return req, errors.New("the helper and the app are different versions; restart the app")
	}
	return req, nil
}

// Dispatch performs one typed request for owner and never panics on bad input.
func Dispatch(ctx context.Context, h Host, req HelperRequest, owner int, progress Progress) (result HelperResult) {
	defer func() {
		if r := recover(); r != nil {
			result = HelperResult{Error: "the helper hit an internal error; nothing further was changed"}
		}
	}()
	if req.Op == "batch" {
		return dispatchBatch(ctx, h, req, owner, progress)
	}
	requester := owner
	owner, err := authorize(h, req, owner) // 0 when a role reaches every runner
	if err != nil {
		result.Error = err.Error()
		_ = recordAudit(req, requester, result)
		return result
	}
	if req.Wait && !req.Force {
		if !waitable[req.Op] {
			return HelperResult{Error: "this cannot wait for a running job; stop the runner when its job finishes, then try again"}
		}
		name := req.Name
		if req.Request != nil {
			name = req.Request.Name
		}
		for { // a new job can start between the wait and the change
			if err := waitIdle(ctx, h, name, owner, progress); err != nil {
				return HelperResult{Error: err.Error()}
			}
			now := req
			now.Wait = false
			if r := Dispatch(ctx, h, now, requester, progress); !r.busy {
				return r
			}
		}
	}
	switch req.Op {
	case "access":
		var v AccessView
		v, err = changeAccess(ctx, h, req.Action, req.Role, req.Kind, req.Name)
		data, _ := json.Marshal(v)
		result.Text = string(data)
	case "backup":
		var b StateBackup
		b, err = backupState()
		data, _ := json.Marshal(b)
		result.Text = string(data)
	case "restore":
		if req.Backup == nil {
			return HelperResult{Error: "missing backup"}
		}
		var rep RestoreReport
		rep, err = restoreState(*req.Backup)
		data, _ := json.Marshal(rep)
		result.Text = string(data)
	case "install":
		if req.Request == nil {
			return HelperResult{Error: "missing runner settings"}
		}
		result.Record, err = Install(ctx, h, *req.Request, req.Token, owner, progress)
	case "repair":
		result.Record, err = Repair(ctx, h, req.Name, owner, req.Force, progress)
	case "remove":
		if req.Remove == nil {
			req.Remove = &RemoveOptions{}
		}
		result.Record, err = Remove(ctx, h, req.Name, *req.Remove, owner, progress)
	case "rename":
		if req.Request == nil {
			return HelperResult{Error: "missing runner settings"}
		}
		if req.Remove == nil {
			req.Remove = &RemoveOptions{}
		}
		result.Record, err = Rename(ctx, h, req.Name, *req.Request, req.Token, req.Remove.Token, owner, req.Force, progress)
	case "register":
		result.Record, err = Reregister(ctx, h, req.Name, req.Token, owner, req.Force, progress)
	case "clean":
		var freed int64
		freed, err = Clean(ctx, h, req.Name, owner, req.Force, progress)
		result.Text = "Freed " + bytesText(freed)
	case "control":
		err = Control(ctx, h, req.Name, req.Action, req.Force, owner)
	case "update":
		result.Record, err = UpdateRunner(ctx, h, req.Name, req.Runner, owner, req.Force, progress)
	case "reconfigure":
		if req.Request == nil {
			return HelperResult{Error: "missing runner settings"}
		}
		result.Record, err = Reconfigure(ctx, h, *req.Request, owner, req.Force, progress)
	case "toolchain", "toolchain-all":
		if req.Tool == nil {
			return HelperResult{Error: "missing toolchain request"}
		}
		var st ToolState
		st, err = Toolchain(ctx, h, *req.Tool, owner, progress)
		data, _ := json.Marshal(st)
		result.Text = string(data)
	case "jit":
		result.Record, err = Supervise(ctx, h, req.Name, req.Token, req.Lines, owner, req.Force, progress)
	case "rollback":
		result.Record, err = RollbackRunner(ctx, h, req.Name, owner, req.Force, progress)
	case "logs":
		result.Text, err = Logs(h, req.Name, req.Lines, owner)
	case "audit":
		result.Text, err = auditText(req.Action, req.Lines)
	case "deps":
		var missing []string
		if missing, err = h.MissingDependencies(nil); err == nil && len(missing) > 0 {
			err = h.InstallDependencies(ctx, missing)
			result.Text = "Installed " + fmt.Sprint(missing)
		}
	default:
		err = errors.New("unknown helper operation")
	}
	if err != nil {
		result.busy = errors.Is(err, errJobRunning)
		result.Error = Redact(err.Error(), req.Token)
		if req.Remove != nil {
			result.Error = Redact(result.Error, req.Remove.Token)
		}
	}
	if err := recordAudit(req, requester, result); err != nil {
		result.Error = strings.TrimSpace(result.Error + " The audit trail could not record this: " + err.Error())
	}
	return result
}

// dispatchBatch runs several requests under one authorization. Each is
// authorized and audited on its own, and a failure does not stop the rest.
func dispatchBatch(ctx context.Context, h Host, req HelperRequest, owner int, progress Progress) HelperResult {
	if len(req.Batch) == 0 || len(req.Batch) > 200 {
		return HelperResult{Error: "a batch holds 1 to 200 operations"}
	}
	for _, sub := range req.Batch {
		if sub.Op == "batch" {
			return HelperResult{Error: "batches cannot be nested; nothing was changed"}
		}
	}
	var out HelperResult
	failed := 0
	for i, sub := range req.Batch {
		if ctx.Err() != nil {
			out.Results = append(out.Results, HelperResult{Error: "cancelled before it started"})
			continue
		}
		sub.Version, sub.Wait = req.Version, sub.Wait || req.Wait
		label := firstSet(sub.Name, sub.Op)
		note(progress, "batch", fmt.Sprintf("%d/%d %s %s", i+1, len(req.Batch), sub.Op, label))
		r := Dispatch(ctx, h, sub, owner, progress)
		if r.Error != "" {
			failed++
		}
		out.Results = append(out.Results, r)
	}
	if failed > 0 {
		out.Error = fmt.Sprintf("%d of %d operations failed", failed, len(req.Batch))
	}
	return out
}
