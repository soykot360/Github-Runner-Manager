package runners

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/user"
	"path/filepath"
	"slices"
	"strconv"
)

// Roles extend what people may do through the helper beyond their own runners.
const (
	RoleAdmin    = "admin"    // every operation on every runner, and access management
	RoleOperator = "operator" // start, stop, restart, repair, update, rollback, logs and dependencies on every runner
	RoleAuditor  = "auditor"  // logs of every runner and the audit trail
	RoleViewer   = "viewer"   // listing only, which needs no helper; recorded for completeness
)

var roleOps = map[string][]string{
	RoleAdmin:    {"install", "repair", "rename", "register", "clean", "reconfigure", "jit", "toolchain", "toolchain-all", "remove", "control", "update", "rollback", "logs", "deps", "audit", "access", "backup", "restore"},
	RoleOperator: {"repair", "clean", "reconfigure", "jit", "toolchain", "control", "update", "rollback", "logs", "deps"},
	RoleAuditor:  {"logs", "audit"},
	RoleViewer:   {},
}

// AccessGrant gives a role to an OS user or group, kept by name and ID so a
// renamed or recreated account does not inherit it.
type AccessGrant struct {
	Role string `json:"role"`
	Kind string `json:"kind"` // user or group
	Name string `json:"name"`
	ID   string `json:"id"` // uid or gid; a SID on Windows
}

type accessPolicy struct {
	Grants []AccessGrant `json:"grants"`
}

// Not .json, so it never meets a runner journal of the same name.
func policyFile() string { return filepath.Join(journalDir(), "access.policy") }

func loadPolicy() (accessPolicy, error) {
	var p accessPolicy
	data, err := os.ReadFile(policyFile())
	if errors.Is(err, fs.ErrNotExist) {
		return p, nil
	}
	if err != nil {
		return p, err
	}
	if err := json.Unmarshal(data, &p); err != nil {
		return p, errors.New("the access policy is damaged; an administrator must fix or delete " + policyFile())
	}
	return p, nil
}

func savePolicy(p accessPolicy) error {
	if err := ensureStateDir(); err != nil {
		return err
	}
	data, err := json.MarshalIndent(p, "", "  ")
	if err != nil {
		return err
	}
	return writeJournalFile(policyFile(), data)
}

// writeJournalFile atomically replaces a file in the root-only journal folder.
func writeJournalFile(path string, data []byte) error {
	if err := os.Mkdir(journalDir(), 0o700); err != nil && !errors.Is(err, fs.ErrExist) {
		return err
	}
	if err := secureJournalDir(journalDir(), -1); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(journalDir(), ".policy-")
	if err != nil {
		return err
	}
	_, werr := tmp.Write(data)
	if err := errors.Join(werr, tmp.Sync(), tmp.Close()); err != nil {
		_ = os.Remove(tmp.Name())
		return err
	}
	return os.Rename(tmp.Name(), path)
}

// actor describes the person a helper request acts for.
type actor struct {
	osAdmin bool     // an administrator of this computer
	roles   []string // granted by the access policy
}

func actorFor(h Host, owner int) (actor, error) {
	if owner == 0 && ownerSID(owner) == "" {
		return actor{osAdmin: true}, nil // root itself, without sudo
	}
	id := strconv.Itoa(owner)
	if sid := ownerSID(owner); sid != "" {
		id = sid
	}
	u, err := user.LookupId(id)
	if err != nil {
		return actor{}, fmt.Errorf("the requesting account could not be identified: %w", err)
	}
	var a actor
	if acct, ok, err := h.LookupUser(u.Username); err == nil && ok {
		a.osAdmin = acct.Admin
	}
	p, err := loadPolicy()
	if err != nil {
		return a, err
	}
	groups, _ := u.GroupIds()
	for _, g := range p.Grants {
		if (g.Kind == "user" && g.ID == u.Uid) || (g.Kind == "group" && slices.Contains(groups, g.ID)) {
			a.roles = append(a.roles, g.Role)
		}
	}
	return a, nil
}

// adminOnly operations need administrator rights or a role granting them.
var adminOnly = map[string]bool{"toolchain-all": true, "access": true, "audit": true, "backup": true, "restore": true}

// can reports whether a role allows op; allRunners whether it reaches
// runners other people set up.
func (a actor) can(op string) (allowed, allRunners bool) {
	for _, r := range a.roles {
		if slices.Contains(roleOps[r], op) {
			return true, true
		}
	}
	if a.osAdmin && adminOnly[op] {
		return true, true
	}
	return !adminOnly[op], false
}

// authorize applies the access policy to a request: it returns the owner ID
// the operation should check (0 means any runner) or an error.
func authorize(h Host, req HelperRequest, owner int) (int, error) {
	a, err := actorFor(h, owner)
	if err != nil {
		return owner, err
	}
	allowed, all := a.can(req.Op)
	if !allowed {
		return owner, fmt.Errorf("your role does not allow %s; an administrator can grant one with: ghrunner access grant", req.Op)
	}
	if all && req.Op != "install" {
		return 0, nil
	}
	return owner, nil
}

// AccessView is the policy as shown to administrators.
type AccessView struct {
	Grants  []AccessGrant `json:"grants"`
	Sudoers string        `json:"sudoers,omitempty"` // drop-in that lets granted non-administrators authorize the helper
}

// changeAccess lists, grants or revokes a role. kind is user or group.
func changeAccess(ctx context.Context, h Host, action, role, kind, name string) (AccessView, error) {
	p, err := loadPolicy()
	if err != nil {
		return AccessView{}, err
	}
	switch action {
	case "list":
	case "grant", "revoke":
		if _, ok := roleOps[role]; !ok {
			return AccessView{}, errors.New("role must be admin, operator, auditor or viewer")
		}
		id, err := principalID(kind, name)
		if err != nil {
			return AccessView{}, err
		}
		g := AccessGrant{Role: role, Kind: kind, Name: name, ID: id}
		p.Grants = slices.DeleteFunc(p.Grants, func(x AccessGrant) bool { return x.Role == role && x.Kind == kind && x.ID == id })
		if action == "grant" {
			p.Grants = append(p.Grants, g)
		}
		if err := savePolicy(p); err != nil {
			return AccessView{}, err
		}
		if err := applySudoers(ctx, p.Grants); err != nil {
			return AccessView{Grants: p.Grants}, err
		}
	default:
		return AccessView{}, errors.New("access action must be list, grant or revoke")
	}
	return AccessView{Grants: p.Grants, Sudoers: sudoersPath()}, nil
}

func principalID(kind, name string) (string, error) {
	switch kind {
	case "user":
		u, err := user.Lookup(name)
		if err != nil {
			return "", fmt.Errorf("no user %s on this computer", name)
		}
		return u.Uid, nil
	case "group":
		g, err := user.LookupGroup(name)
		if err != nil {
			return "", fmt.Errorf("no group %s on this computer", name)
		}
		return g.Gid, nil
	}
	return "", errors.New("grant to a user or a group")
}

// Access manages roles through the helper.
func Access(ctx context.Context, action, role, kind, name string) (AccessView, error) {
	res, err := Call(ctx, HelperRequest{Op: "access", Action: action, Role: role, Kind: kind, Name: name}, nil)
	if err == nil && res.Error != "" {
		err = errors.New(res.Error)
	}
	var v AccessView
	if err == nil {
		err = json.Unmarshal([]byte(res.Text), &v)
	}
	return v, err
}
