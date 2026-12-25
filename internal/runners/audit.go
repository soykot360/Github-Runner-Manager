package runners

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/user"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"time"

	"github.com/gofrs/flock"
)

// AuditEntry is one change the privileged helper made or refused. Entries
// form a hash chain: each names the hash of the one before it, so editing or
// deleting an entry breaks every hash after it. Tokens never appear here.
type AuditEntry struct {
	Seq     int64     `json:"seq"`
	Time    time.Time `json:"time"`
	Actor   string    `json:"actor"`    // account name of the person who asked
	ActorID string    `json:"actor_id"` // their uid, or SID on Windows
	Op      string    `json:"op"`
	Runner  string    `json:"runner,omitempty"`
	Detail  string    `json:"detail,omitempty"`
	Result  string    `json:"result"` // ok or failed
	Error   string    `json:"error,omitempty"`
	Prev    string    `json:"prev"`
	Hash    string    `json:"hash"`
}

// AuditReport is the outcome of checking the chain.
type AuditReport struct {
	Entries int64  `json:"entries"`
	First   int64  `json:"first_seq"`
	Head    string `json:"head"` // hash of the newest entry; keep a copy to detect a rewritten log
	OK      bool   `json:"ok"`
	Problem string `json:"problem,omitempty"`
}

const (
	auditRotateBytes = 1 << 20 // kept files (at most 21 MiB) fit one helper reply
	auditKeepFiles   = 20
)

func auditDir() string  { return filepath.Join(journalDir(), "audit") }
func auditFile() string { return filepath.Join(auditDir(), "audit.log") }

func (e AuditEntry) digest() string {
	e.Hash = ""
	data, _ := json.Marshal(e)
	sum := sha256.Sum256(append([]byte(e.Prev+"\n"), data...))
	return hex.EncodeToString(sum[:])
}

// audited lists the operations that change the computer.
var audited = map[string]bool{"toolchain": true, "toolchain-all": true, "jit": true, "reconfigure": true, "backup": true, "restore": true, "access": true, "install": true, "repair": true, "rename": true, "register": true, "clean": true, "remove": true, "control": true, "update": true, "rollback": true, "deps": true}

// recordAudit appends what a helper request did. A failure to record is
// returned so the caller can report it; the change itself already happened.
func recordAudit(req HelperRequest, owner int, result HelperResult) error {
	if !audited[req.Op] {
		return nil
	}
	e := AuditEntry{Time: time.Now().UTC(), ActorID: strconv.Itoa(owner), Op: req.Op, Runner: req.Name, Result: "ok", Error: result.Error}
	if sid := ownerSID(owner); sid != "" {
		e.ActorID = sid
	}
	if u, err := user.LookupId(e.ActorID); err == nil {
		e.Actor = u.Username
	}
	switch {
	case req.Op == "install" && req.Request != nil:
		e.Runner = req.Request.Name
		e.Detail = fmt.Sprintf("%s %s as %s, profile %s", req.Request.Target.Scope, req.Request.Target.Name, req.Request.User, firstSet(req.Request.Profile, Restricted))
	case req.Op == "reconfigure" && req.Request != nil:
		e.Detail = fmt.Sprintf("folders=%d docker=%v boot=%v outbound=%q labels=%v group=%q variables=%d cpu=%d memory=%d", len(req.Request.Folders), req.Request.Docker, req.Request.StartAtBoot, req.Request.Outbound, req.Request.Labels, req.Request.Group, len(req.Request.Env), req.Request.CPUPercent, req.Request.MemoryMB)
	case req.Op == "rename" && req.Request != nil:
		e.Detail = "to " + req.Request.Name
	case req.Tool != nil:
		e.Detail = fmt.Sprintf("%s %s %s runners=%v copy=%v purge=%v", req.Tool.Action, req.Tool.Tool, req.Tool.Spec, req.Tool.Runners, req.Tool.Copy, req.Tool.Purge)
	case req.Op == "control":
		e.Detail = req.Action
	case req.Op == "access":
		if req.Action == "list" {
			return nil
		}
		e.Detail = fmt.Sprintf("%s %s to %s %s", req.Action, req.Role, req.Kind, req.Name)
	case req.Op == "update":
		e.Detail = "to " + firstSet(req.Runner, "the pinned version")
	case req.Op == "remove" && req.Remove != nil:
		e.Detail = fmt.Sprintf("unregister=%v delete_workspace=%v delete_user=%v", req.Remove.Unregister, req.Remove.DeleteWorkspace, req.Remove.DeleteUser)
	}
	if req.Force || req.Remove != nil && req.Remove.Force {
		e.Detail = strings.TrimSpace(e.Detail + " (forced)")
	}
	if result.Error != "" {
		e.Result = "failed"
	}
	return appendAudit(e)
}

func appendAudit(e AuditEntry) error {
	if err := ensureStateDir(); err != nil {
		return err
	}
	for _, d := range []string{journalDir(), auditDir()} {
		if err := os.Mkdir(d, 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
			return err
		}
		if err := secureJournalDir(d, -1); err != nil {
			return err
		}
	}
	l := flock.New(filepath.Join(auditDir(), "audit.lock"))
	if err := l.Lock(); err != nil {
		return err
	}
	defer l.Unlock()
	last, err := lastAudit()
	if err != nil {
		return err
	}
	e.Seq, e.Prev = last.Seq+1, last.Hash
	e.Hash = e.digest()
	if info, err := os.Stat(auditFile()); err == nil && info.Size() > auditRotateBytes {
		if err := os.Rename(auditFile(), filepath.Join(auditDir(), fmt.Sprintf("audit-%012d.log", last.Seq))); err != nil {
			return err
		}
		pruneAudit()
	}
	f, err := os.OpenFile(auditFile(), os.O_WRONLY|os.O_APPEND|os.O_CREATE, 0o600)
	if err != nil {
		return err
	}
	data, _ := json.Marshal(e)
	_, werr := f.Write(append(data, '\n'))
	return errors.Join(werr, f.Sync(), f.Close())
}

// auditFiles lists the log files oldest first.
func auditFiles() []string {
	rotated, _ := filepath.Glob(filepath.Join(auditDir(), "audit-*.log"))
	sort.Strings(rotated)
	if _, err := os.Stat(auditFile()); err == nil {
		rotated = append(rotated, auditFile())
	}
	return rotated
}

func pruneAudit() {
	files := auditFiles()
	for len(files) > auditKeepFiles+1 {
		_ = os.Remove(files[0])
		files = files[1:]
	}
}

func lastAudit() (AuditEntry, error) {
	files := auditFiles()
	if len(files) == 0 {
		return AuditEntry{}, nil
	}
	var last AuditEntry
	err := scanAudit(files[len(files)-1], func(e AuditEntry, _ []byte) error { last = e; return nil })
	if err == nil && last.Seq == 0 && len(files) > 1 {
		err = scanAudit(files[len(files)-2], func(e AuditEntry, _ []byte) error { last = e; return nil })
	}
	return last, err
}

func scanAudit(path string, fn func(AuditEntry, []byte) error) error {
	f, err := os.Open(path)
	if err != nil {
		return err
	}
	defer f.Close()
	s := bufio.NewScanner(f)
	s.Buffer(make([]byte, 64<<10), 1<<20)
	for s.Scan() {
		var e AuditEntry
		if err := json.Unmarshal(s.Bytes(), &e); err != nil {
			return fmt.Errorf("%s: unreadable audit entry: %w", filepath.Base(path), err)
		}
		if err := fn(e, s.Bytes()); err != nil {
			return err
		}
	}
	return s.Err()
}

// VerifyAudit checks every hash and link of the kept log files. Entries
// removed by retention are reported through First.
func VerifyAudit() (AuditReport, error) {
	var r AuditReport
	var prev string
	for _, path := range auditFiles() {
		err := scanAudit(path, func(e AuditEntry, _ []byte) error {
			switch {
			case r.Entries == 0:
				r.First = e.Seq
			case e.Seq != r.First+r.Entries:
				return fmt.Errorf("entry %d follows %d: entries are missing or reordered", e.Seq, r.First+r.Entries-1)
			case e.Prev != prev:
				return fmt.Errorf("entry %d does not link to the entry before it", e.Seq)
			}
			if e.digest() != e.Hash {
				return fmt.Errorf("entry %d was changed after it was written", e.Seq)
			}
			prev = e.Hash
			r.Entries++
			return nil
		})
		if err != nil {
			r.Problem = err.Error()
			return r, nil
		}
	}
	r.Head, r.OK = prev, true
	return r, nil
}

// ReadAudit returns the newest limit entries, newest last.
func ReadAudit(limit int) ([]AuditEntry, error) {
	if limit <= 0 || limit > 10000 {
		limit = 200
	}
	var out []AuditEntry
	for _, path := range auditFiles() {
		if err := scanAudit(path, func(e AuditEntry, _ []byte) error {
			out = append(out, e)
			if len(out) > limit {
				out = out[1:]
			}
			return nil
		}); err != nil {
			return out, err
		}
	}
	return out, nil
}

// ExportAudit writes the kept entries as JSON Lines, exactly as recorded, so
// an exported copy verifies on its own.
func ExportAudit(w io.Writer) error {
	for _, path := range auditFiles() {
		if err := scanAudit(path, func(_ AuditEntry, line []byte) error {
			_, err := w.Write(append(bytes.Clone(line), '\n'))
			return err
		}); err != nil {
			return err
		}
	}
	return nil
}

// auditText serves the helper's read-only audit operations as JSON.
func auditText(action string, limit int) (string, error) {
	var v any
	var err error
	var buf bytes.Buffer
	switch action {
	case "list":
		v, err = ReadAudit(limit)
	case "verify":
		v, err = VerifyAudit()
	case "export":
		err = ExportAudit(&buf)
		return buf.String(), err
	default:
		return "", errors.New("audit action must be list, verify or export")
	}
	if err != nil {
		return "", err
	}
	data, err := json.Marshal(v)
	return string(data), err
}

// BackupState returns the runner state of this computer through the helper.
func BackupState(ctx context.Context) (StateBackup, error) {
	var b StateBackup
	res, err := Call(ctx, HelperRequest{Op: "backup"}, nil)
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	if err == nil {
		err = json.Unmarshal([]byte(res.Text), &b)
	}
	return b, err
}

// RestoreState brings back missing runner journals and the access policy.
func RestoreState(ctx context.Context, b StateBackup) (RestoreReport, error) {
	var r RestoreReport
	res, err := Call(ctx, HelperRequest{Op: "restore", Backup: &b}, nil)
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	if err == nil {
		err = json.Unmarshal([]byte(res.Text), &r)
	}
	return r, err
}

// Audit reads the audit trail through the helper: it is readable by
// administrators only. action is list, verify or export.
func Audit(ctx context.Context, action string, limit int) (string, error) {
	res, err := Call(ctx, HelperRequest{Op: "audit", Action: action, Lines: limit}, nil)
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	return res.Text, err
}
