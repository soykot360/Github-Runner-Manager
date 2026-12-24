package runners

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/noconsole"
	"github.com/soykot360/Github-Runner-Manager/internal/toolchain"
)

// ToolRequest asks the helper to change toolchains.
type ToolRequest struct {
	Action  string   `json:"action"` // install, remove, pin, update, rollback, repair
	Tool    string   `json:"tool"`
	Spec    string   `json:"spec,omitempty"`    // version or prefix; latest; lts (Node, Java)
	Runners []string `json:"runners,omitempty"` // empty: every managed runner (administrators)
	Copy    bool     `json:"copy,omitempty"`    // a writable copy per runner instead of a link to the shared store
	Purge   bool     `json:"purge,omitempty"`   // remove: also delete the shared copy when no runner uses it
}

// ToolState is what is installed; readable by everyone, written by the helper.
type ToolState struct {
	Store    []StoredTool   `json:"store"`
	Attached []AttachedTool `json:"attached"`
	Pins     []ToolPin      `json:"pins"`
	History  []ToolEvent    `json:"history"`
}

type StoredTool struct {
	Tool    string    `json:"tool"`
	Version string    `json:"version"`
	Arch    string    `json:"arch"`
	Path    string    `json:"path"`
	Digest  string    `json:"digest"`
	Source  string    `json:"source"`
	Time    time.Time `json:"installed"`
}

type AttachedTool struct {
	Runner   string `json:"runner"`
	Tool     string `json:"tool"`
	Version  string `json:"version"`
	Arch     string `json:"arch"`
	Mode     string `json:"mode"` // link or copy
	Verified string `json:"verified"`
}

type ToolPin struct {
	Runner string `json:"runner"`
	Tool   string `json:"tool"`
	Spec   string `json:"spec"`
}

type ToolEvent struct {
	Time    time.Time `json:"time"`
	Action  string    `json:"action"`
	Runner  string    `json:"runner,omitempty"`
	Tool    string    `json:"tool"`
	From    string    `json:"from,omitempty"`
	To      string    `json:"to,omitempty"`
	Detail  string    `json:"detail,omitempty"`
	ActorID int       `json:"actor_uid"`
}

const maxToolHistory = 2000

func toolStatePath() string { return filepath.Join(stateDir(), "toolchains.json") }
func toolStore() string     { return filepath.Join(Base, "toolcache") }

// toolCache is the runner's own tool cache, where actions/setup-* look.
func toolCache(rec *Record) string { return filepath.Join(rec.Request.WorkspaceFor(), "_tool") }

// LoadToolState reads the toolchain state; it holds no secrets.
func LoadToolState() (ToolState, error) {
	var s ToolState
	data, err := os.ReadFile(toolStatePath())
	if errors.Is(err, fs.ErrNotExist) {
		return s, nil
	}
	if err == nil {
		err = json.Unmarshal(data, &s)
	}
	return s, err
}

func saveToolState(s ToolState) error {
	if len(s.History) > maxToolHistory {
		s.History = s.History[len(s.History)-maxToolHistory:]
	}
	data, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return err
	}
	tmp, err := os.CreateTemp(stateDir(), ".toolchains-")
	if err != nil {
		return err
	}
	_, werr := tmp.Write(data)
	if err := errors.Join(werr, tmp.Chmod(0o644), tmp.Close()); err != nil {
		_ = os.Remove(tmp.Name())
		return err
	}
	return os.Rename(tmp.Name(), toolStatePath())
}

// ToolPlatform describes this computer for the toolchain catalogs.
func ToolPlatform() toolchain.Platform { return platform() }

func platform() toolchain.Platform {
	p := toolchain.Platform{OS: runtime.GOOS, Arch: runtime.GOARCH}
	if f, err := os.Open("/etc/os-release"); err == nil {
		defer f.Close()
		fields := map[string]string{}
		s := bufio.NewScanner(f)
		for s.Scan() {
			if k, v, ok := strings.Cut(s.Text(), "="); ok {
				fields[k] = strings.Trim(v, `"`)
			}
		}
		if fields["ID"] == "ubuntu" {
			p.UbuntuVersion = fields["VERSION_ID"]
		}
	}
	return p
}

// toolHost holds what tests replace: resolving and fetching artifacts.
var resolveTool = func(ctx context.Context, c toolchain.Catalog, spec string) (toolchain.Artifact, error) {
	return c.Resolve(ctx, spec, platform())
}
var fetchTool = toolchain.Download

// Toolchain runs one toolchain action. owner 0 may act on every runner.
func Toolchain(ctx context.Context, h Host, req ToolRequest, owner int, progress Progress) (ToolState, error) {
	cat, err := toolchain.Lookup(req.Tool)
	if err != nil {
		return ToolState{}, err
	}
	if err := toolchain.ValidSpec(req.Spec); err != nil {
		return ToolState{}, err
	}
	if len(req.Runners) == 0 && owner != 0 {
		return ToolState{}, errors.New("changing every runner's toolchains needs administrator rights or the admin role; name your runners with --runner")
	}
	unlockHost, err := lockHost(ctx)
	if err != nil {
		return ToolState{}, err
	}
	defer unlockHost()
	recs, err := toolTargets(req.Runners, owner)
	if err != nil {
		return ToolState{}, err
	}
	st, err := LoadToolState()
	if err != nil {
		return st, err
	}
	t := &toolRun{ctx: ctx, h: h, cat: cat, st: &st, owner: owner, progress: progress}
	switch req.Action {
	case "install":
		err = t.install(req, recs)
	case "update":
		err = t.update(req, recs)
	case "remove":
		err = t.remove(req, recs)
	case "rollback":
		err = t.rollback(recs)
	case "repair":
		err = t.repair(req, recs)
	case "pin":
		for _, r := range targetNames(req.Runners, recs) {
			st.Pins = slices.DeleteFunc(st.Pins, func(p ToolPin) bool { return p.Runner == r && p.Tool == req.Tool })
			if req.Spec != "" {
				st.Pins = append(st.Pins, ToolPin{Runner: r, Tool: req.Tool, Spec: req.Spec})
			}
			t.event("pin", r, "", req.Spec, "")
		}
	default:
		err = errors.New("toolchain action must be install, update, remove, rollback, repair or pin")
	}
	return st, errors.Join(err, saveToolState(st))
}

// targetNames gives the pin key: "" for every runner when none was named.
func targetNames(named []string, recs []*Record) []string {
	if len(named) == 0 {
		return []string{""}
	}
	var out []string
	for _, r := range recs {
		out = append(out, r.Request.Name)
	}
	return out
}

func toolTargets(names []string, owner int) ([]*Record, error) {
	if len(names) == 0 {
		return List()
	}
	var out []*Record
	for _, n := range names {
		rec, err := LoadRecord(n)
		if err != nil {
			return nil, err
		}
		if owner != 0 && rec.Owner != owner {
			return nil, fmt.Errorf("runner %s belongs to another user of this computer", n)
		}
		out = append(out, rec)
	}
	return out, nil
}

type toolRun struct {
	ctx      context.Context
	h        Host
	cat      toolchain.Catalog
	st       *ToolState
	owner    int
	progress Progress
}

func (t *toolRun) note(detail string) { note(t.progress, "toolchain", detail) }

func (t *toolRun) event(action, runner, from, to, detail string) {
	t.st.History = append(t.st.History, ToolEvent{Time: time.Now().UTC(), Action: action, Runner: runner, Tool: t.cat.Name(), From: from, To: to, Detail: detail, ActorID: t.owner})
}

func (t *toolRun) stored(version, arch string) *StoredTool {
	for i, s := range t.st.Store {
		if s.Tool == t.cat.Name() && s.Version == version && s.Arch == arch {
			return &t.st.Store[i]
		}
	}
	return nil
}

func storePath(c toolchain.Catalog, version, arch string) string {
	return filepath.Join(toolStore(), c.CacheName(), version, arch)
}

// ensureStored downloads, verifies and unpacks an artifact into the shared,
// root-owned store unless it is already there.
func (t *toolRun) ensureStored(a toolchain.Artifact, replace bool) (*StoredTool, error) {
	if s := t.stored(a.Version, a.Arch); s != nil && !replace {
		if _, err := os.Stat(s.Path); err == nil {
			return s, nil
		}
	}
	if err := ensureStateDir(); err != nil {
		return nil, err
	}
	for _, d := range []string{toolStore(), filepath.Join(toolStore(), t.cat.CacheName()), filepath.Join(toolStore(), t.cat.CacheName(), a.Version)} {
		if err := os.Mkdir(d, 0o755); err != nil && !errors.Is(err, fs.ErrExist) {
			return nil, err
		}
		if info, err := os.Lstat(d); err != nil || !info.IsDir() || !ownedByAdminOr(d, info, nil) {
			return nil, fmt.Errorf("%s must be a folder owned by an administrator", d)
		}
	}
	t.note(fmt.Sprintf("Downloading %s %s (%s) from %s", t.cat.Name(), a.Version, a.Arch, hostOf(a.URL)))
	stage, err := os.MkdirTemp(toolStore(), ".stage-")
	if err != nil {
		return nil, err
	}
	defer os.RemoveAll(stage)
	archive, err := fetchTool(t.ctx, a, stage)
	if err != nil {
		return nil, err
	}
	tree := filepath.Join(stage, "tree")
	if err := toolchain.Extract(t.ctx, archive, a.Format, a.Strip, tree); err != nil {
		return nil, fmt.Errorf("unpacking %s %s: %w", t.cat.Name(), a.Version, err)
	}
	if err := postInstall(t.ctx, t.cat, tree); err != nil {
		return nil, err
	}
	if err := os.Chmod(tree, 0o755); err != nil {
		return nil, err
	}
	dest := storePath(t.cat, a.Version, a.Arch)
	old := dest + ".old"
	_ = os.RemoveAll(old)
	if err := os.Rename(dest, old); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return nil, err
	}
	if err := os.Rename(tree, dest); err != nil {
		_ = os.Rename(old, dest)
		return nil, err
	}
	_ = os.RemoveAll(old)
	digest := "sha256:" + a.SHA256
	if a.SHA512 != "" {
		digest = "sha512:" + a.SHA512
	}
	entry := StoredTool{Tool: t.cat.Name(), Version: a.Version, Arch: a.Arch, Path: dest, Digest: digest, Source: a.URL, Time: time.Now().UTC()}
	t.st.Store = slices.DeleteFunc(t.st.Store, func(s StoredTool) bool {
		return s.Tool == entry.Tool && s.Version == entry.Version && s.Arch == entry.Arch
	})
	t.st.Store = append(t.st.Store, entry)
	t.note(fmt.Sprintf("Verified %s and stored it in %s", digest[:15]+"…", dest))
	return &t.st.Store[len(t.st.Store)-1], nil
}

// postInstall finishes builds that expect their own setup script.
func postInstall(ctx context.Context, c toolchain.Catalog, tree string) error {
	if c.Name() != "python" {
		return nil
	}
	py := filepath.Join(tree, "bin", "python3")
	if runtime.GOOS == "windows" {
		py = filepath.Join(tree, "python.exe")
	} else if _, err := os.Lstat(filepath.Join(tree, "bin", "python")); errors.Is(err, fs.ErrNotExist) {
		if err := os.Symlink("python3", filepath.Join(tree, "bin", "python")); err != nil {
			return err
		}
	}
	for _, name := range []string{"setup.sh", "setup.ps1", "build_output.txt"} {
		_ = os.Remove(filepath.Join(tree, name))
	}
	cmd := exec.CommandContext(ctx, py, "-m", "ensurepip", "--default-pip")
	noconsole.Hide(cmd)
	if out, err := cmd.CombinedOutput(); err != nil {
		return fmt.Errorf("installing pip into Python: %s", failure(string(out), err))
	}
	return nil
}

func hostOf(raw string) string {
	_, rest, _ := strings.Cut(raw, "://")
	h, _, _ := strings.Cut(rest, "/")
	return h
}

// attach puts a stored version into a runner's tool cache as the runner user:
// a link to the shared copy, or a writable copy of its own.
func (t *toolRun) attach(rec *Record, s *StoredTool, copyIt bool) error {
	acct, ok, err := t.h.LookupUser(rec.Request.User)
	if err != nil || !ok {
		return errors.Join(err, fmt.Errorf("user %s no longer exists", rec.Request.User))
	}
	dst := filepath.Join(toolCache(rec), t.cat.CacheName(), s.Version, s.Arch)
	mode := "link"
	if copyIt {
		mode = "copy"
	}
	if out, err := runAsScript(t.ctx, t.h, acct, mode, dst, s.Path); err != nil {
		return fmt.Errorf("adding %s %s to %s: %s", t.cat.Name(), s.Version, rec.Request.Name, failure(out, err))
	}
	bin, args := t.cat.Binary(platform())
	out, err := t.h.RunAs(t.ctx, acct, rec.Request.WorkspaceFor(), nil, filepath.Join(dst, filepath.FromSlash(bin)), args...)
	if err != nil {
		return fmt.Errorf("%s %s does not run as %s: %s", t.cat.Name(), s.Version, acct.Name, failure(out, err))
	}
	verified := strings.TrimSpace(firstLine(out))
	t.st.Attached = slices.DeleteFunc(t.st.Attached, func(a AttachedTool) bool {
		return a.Runner == rec.Request.Name && a.Tool == s.Tool && a.Version == s.Version && a.Arch == s.Arch
	})
	t.st.Attached = append(t.st.Attached, AttachedTool{Runner: rec.Request.Name, Tool: s.Tool, Version: s.Version, Arch: s.Arch, Mode: mode, Verified: verified})
	t.note(fmt.Sprintf("%s: %s %s ready (%s), as %s: %s", rec.Request.Name, t.cat.Name(), s.Version, mode, acct.Name, verified))
	return nil
}

func (t *toolRun) detach(rec *Record, version, arch string) error {
	acct, ok, err := t.h.LookupUser(rec.Request.User)
	if err != nil || !ok {
		return errors.Join(err, fmt.Errorf("user %s no longer exists", rec.Request.User))
	}
	dst := filepath.Join(toolCache(rec), t.cat.CacheName(), version, arch)
	if out, err := runAsScript(t.ctx, t.h, acct, "remove", dst, ""); err != nil {
		return fmt.Errorf("removing %s %s from %s: %s", t.cat.Name(), version, rec.Request.Name, failure(out, err))
	}
	t.st.Attached = slices.DeleteFunc(t.st.Attached, func(a AttachedTool) bool {
		return a.Runner == rec.Request.Name && a.Tool == t.cat.Name() && a.Version == version && a.Arch == arch
	})
	return nil
}

func firstLine(s string) string {
	line, _, _ := strings.Cut(strings.TrimSpace(s), "\n")
	return line
}

func (t *toolRun) install(req ToolRequest, recs []*Record) error {
	a, err := resolveTool(t.ctx, t.cat, req.Spec)
	if err != nil {
		return err
	}
	s, err := t.ensureStored(a, false)
	if err != nil {
		return err
	}
	var errs []error
	for _, rec := range recs {
		if err := t.attach(rec, s, req.Copy); err != nil {
			errs = append(errs, err)
			continue
		}
		t.event("install", rec.Request.Name, "", a.Version, "")
	}
	return errors.Join(errs...)
}

// installed lists the versions of this tool a runner has, newest first.
func (t *toolRun) installed(runner string) []AttachedTool {
	var out []AttachedTool
	for _, a := range t.st.Attached {
		if a.Runner == runner && a.Tool == t.cat.Name() {
			out = append(out, a)
		}
	}
	slices.SortFunc(out, func(a, b AttachedTool) int { return toolchain.Compare(b.Version, a.Version) })
	return out
}

func (t *toolRun) pin(runner string) string {
	for _, key := range []string{runner, ""} {
		for _, p := range t.st.Pins {
			if p.Runner == key && p.Tool == t.cat.Name() {
				return p.Spec
			}
		}
	}
	return ""
}

// update installs the newest version allowed by the pin (or the major
// version installed) beside the current one.
func (t *toolRun) update(req ToolRequest, recs []*Record) error {
	var errs []error
	for _, rec := range recs {
		have := t.installed(rec.Request.Name)
		if len(have) == 0 {
			continue
		}
		spec := firstSet(req.Spec, t.pin(rec.Request.Name))
		if spec == "" {
			spec, _, _ = strings.Cut(have[0].Version, ".")
		}
		a, err := resolveTool(t.ctx, t.cat, spec)
		if err != nil {
			errs = append(errs, err)
			continue
		}
		if toolchain.Compare(a.Version, have[0].Version) <= 0 {
			t.note(fmt.Sprintf("%s: %s %s is the newest allowed by %q", rec.Request.Name, t.cat.Name(), have[0].Version, spec))
			continue
		}
		s, err := t.ensureStored(a, false)
		if err == nil {
			err = t.attach(rec, s, have[0].Mode == "copy")
		}
		if err != nil {
			errs = append(errs, err)
			continue
		}
		t.event("update", rec.Request.Name, have[0].Version, a.Version, "kept "+have[0].Version+" beside it")
	}
	return errors.Join(errs...)
}

// rollback removes the version the last update added; the one it replaced
// stayed installed.
func (t *toolRun) rollback(recs []*Record) error {
	var errs []error
	for _, rec := range recs {
		var last *ToolEvent
		for i := len(t.st.History) - 1; i >= 0; i-- {
			e := t.st.History[i]
			if e.Runner == rec.Request.Name && e.Tool == t.cat.Name() && (e.Action == "update" || e.Action == "rollback") {
				last = &t.st.History[i]
				break
			}
		}
		if last == nil || last.Action == "rollback" {
			errs = append(errs, fmt.Errorf("%s: no %s update to roll back", rec.Request.Name, t.cat.Name()))
			continue
		}
		for _, a := range t.installed(rec.Request.Name) {
			if a.Version == last.To {
				if err := t.detach(rec, a.Version, a.Arch); err != nil {
					errs = append(errs, err)
				}
			}
		}
		t.event("rollback", rec.Request.Name, last.To, last.From, "")
		t.note(fmt.Sprintf("%s: back to %s %s", rec.Request.Name, t.cat.Name(), last.From))
	}
	return errors.Join(errs...)
}

func (t *toolRun) remove(req ToolRequest, recs []*Record) error {
	if req.Spec == "" || req.Spec == "latest" {
		return errors.New("name the exact version to remove")
	}
	var errs []error
	for _, rec := range recs {
		for _, a := range t.installed(rec.Request.Name) {
			if a.Version == req.Spec {
				if err := t.detach(rec, a.Version, a.Arch); err != nil {
					errs = append(errs, err)
					continue
				}
				t.event("remove", rec.Request.Name, a.Version, "", "")
			}
		}
	}
	if req.Purge {
		for _, s := range slices.Clone(t.st.Store) {
			if s.Tool != t.cat.Name() || s.Version != req.Spec {
				continue
			}
			if users := t.users(s.Version, s.Arch); len(users) > 0 {
				errs = append(errs, fmt.Errorf("kept the shared %s %s: still used by %s", s.Tool, s.Version, strings.Join(users, ", ")))
				continue
			}
			if err := os.RemoveAll(s.Path); err != nil {
				errs = append(errs, err)
				continue
			}
			t.st.Store = slices.DeleteFunc(t.st.Store, func(x StoredTool) bool { return x == s })
			t.event("purge", "", s.Version, "", s.Path)
		}
	}
	return errors.Join(errs...)
}

func (t *toolRun) users(version, arch string) []string {
	var out []string
	for _, a := range t.st.Attached {
		if a.Tool == t.cat.Name() && a.Version == version && a.Arch == arch && a.Mode == "link" {
			out = append(out, a.Runner)
		}
	}
	return out
}

// repair downloads and verifies a stored version again, then re-adds it to
// the runners that use it.
func (t *toolRun) repair(req ToolRequest, recs []*Record) error {
	if req.Spec == "" || req.Spec == "latest" {
		return errors.New("name the exact version to repair")
	}
	a, err := resolveTool(t.ctx, t.cat, req.Spec)
	if err != nil {
		return err
	}
	if a.Version != req.Spec {
		return fmt.Errorf("%s %s is no longer published; remove it instead", t.cat.Name(), req.Spec)
	}
	s, err := t.ensureStored(a, true)
	if err != nil {
		return err
	}
	var errs []error
	for _, rec := range recs {
		for _, at := range t.installed(rec.Request.Name) {
			if at.Version == s.Version && at.Arch == s.Arch {
				errs = append(errs, t.attach(rec, s, at.Mode == "copy"))
			}
		}
	}
	t.event("repair", "", "", s.Version, "")
	return errors.Join(errs...)
}
