package runners

import (
	"bytes"
	"crypto/rand"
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
	"slices"
	"strconv"
	"strings"
	"time"

	cryptovault "github.com/soykot360/Github-Runner-Manager/internal/vault"
)

// StateBackup holds what the manager knows about the runners on this
// computer: each journal (request, what setup created), the access policy,
// and per runner user the folder access the manager replaced and the OS
// rights it added, which removal needs to undo exactly its own changes. It
// holds no secrets: registration credentials stay with the runner, so a lost
// runner is set up again rather than restored.
type StateBackup struct {
	Format  string                            `json:"format"`
	Created time.Time                         `json:"created"`
	Host    string                            `json:"host"`
	Records []*Record                         `json:"records"`
	Policy  accessPolicy                      `json:"access_policy"`
	Priors  map[string]map[string]ACLSnapshot `json:"acl_priors,omitempty"`   // user: path: access before the first grant
	Rights  map[string][]string               `json:"added_rights,omitempty"` // user: OS rights the manager added
	// Checksum is the SHA-256 of a ghrunner-state/1 backup with this field
	// empty. Version 2 files are encrypted and authenticated instead.
	Checksum string `json:"checksum"` // no omitempty: version 1 sums were made with it present
}

// RestoreReport says what a restore did with each runner.
type RestoreReport struct {
	Format   string            `json:"format"`
	Restored []string          `json:"restored"`
	Skipped  map[string]string `json:"skipped,omitempty"` // runner: why
	Policy   string            `json:"access_policy"`     // restored, kept or none
}

const (
	stateBackupV1 = "ghrunner-state/1" // checksummed JSON; readable for migration only
	stateBackupV2 = "ghrunner-state/2"
	stateMagic    = "GRMSTATE2"
	stateSalt     = 16

	// MaxStateBackup bounds the backup's JSON so a restore fits the helper's
	// request limit and the helper's reply, which carries it as an escaped
	// string, fits the client's; a larger one is refused when it is made, not
	// when it is needed.
	MaxStateBackup = maxRequest/2 - 64<<10
	// MaxStateFile bounds an encrypted backup file.
	MaxStateFile = len(stateMagic) + stateSalt + MaxStateBackup + 28
)

// addedRights the manager may record and therefore restore.
var knownRights = []string{"SeServiceLogonRight"}

func (b StateBackup) sum() string {
	b.Checksum = ""
	data, _ := json.Marshal(b)
	s := sha256.Sum256(data)
	return hex.EncodeToString(s[:])
}

func backupState() (StateBackup, error) {
	records, err := ListStrict() // a backup must not silently leave a runner out
	if err != nil {
		return StateBackup{}, err
	}
	policy, err := loadPolicy()
	if err != nil {
		return StateBackup{}, err
	}
	host, _ := os.Hostname()
	b := StateBackup{Format: stateBackupV2, Created: time.Now().UTC(), Host: host, Records: records, Policy: policy,
		Priors: map[string]map[string]ACLSnapshot{}, Rights: map[string][]string{}}
	for _, r := range records {
		u := r.Request.User
		if _, done := b.Priors[u]; done {
			continue
		}
		priors, err := loadPriors(u)
		if err != nil {
			return StateBackup{}, err
		}
		if len(priors) > 0 {
			b.Priors[u] = priors
		}
		rights, err := loadAddedRights(u)
		if err != nil {
			return StateBackup{}, err
		}
		if len(rights) > 0 {
			b.Rights[u] = rights
		}
	}
	if data, _ := json.Marshal(b); len(data) > MaxStateBackup {
		return StateBackup{}, fmt.Errorf("the runner state is %d bytes, more than a backup can restore (%d); nothing was saved", len(data), MaxStateBackup)
	}
	return b, nil
}

// SealStateBackup encrypts and authenticates a backup with a passphrase.
func SealStateBackup(b StateBackup, passphrase []byte) ([]byte, error) {
	if err := cryptovault.CheckPassphrase(passphrase); err != nil {
		return nil, err
	}
	if b.Format != stateBackupV2 {
		return nil, errors.New("only current runner state backups can be saved")
	}
	plain, err := json.Marshal(b)
	if err != nil {
		return nil, err
	}
	defer clear(plain)
	if len(plain) > MaxStateBackup {
		return nil, errors.New("the runner state is too large to back up")
	}
	header := make([]byte, len(stateMagic)+stateSalt)
	copy(header, stateMagic)
	if _, err := rand.Read(header[len(stateMagic):]); err != nil {
		return nil, err
	}
	key := cryptovault.PassphraseKey(passphrase, header[len(stateMagic):])
	defer clear(key)
	sealed, err := cryptovault.Seal(key, plain, header)
	if err != nil {
		return nil, err
	}
	return append(header, sealed...), nil
}

// IsLegacyStateBackup reports a ghrunner-state/1 file: plain checksummed
// JSON that needs no passphrase.
func IsLegacyStateBackup(data []byte) bool {
	return len(bytes.TrimSpace(data)) > 0 && bytes.TrimSpace(data)[0] == '{'
}

// OpenStateBackup decrypts a backup file (or reads a version 1 one) and
// validates it. Nothing on this computer changes.
func OpenStateBackup(data, passphrase []byte) (StateBackup, error) {
	var b StateBackup
	if len(data) > MaxStateFile {
		return b, errors.New("the backup is larger than a runner state backup can be")
	}
	plain := data
	if !IsLegacyStateBackup(data) {
		if err := cryptovault.CheckPassphrase(passphrase); err != nil {
			return b, err
		}
		head := len(stateMagic) + stateSalt
		if len(data) < head+28 || string(data[:len(stateMagic)]) != stateMagic {
			return b, errors.New("this is not a runner state backup from this program")
		}
		key := cryptovault.PassphraseKey(passphrase, data[len(stateMagic):head])
		defer clear(key)
		var err error
		if plain, err = cryptovault.Open(key, data[head:], data[:head]); err != nil {
			return b, errors.New("the passphrase is wrong, or the backup was changed or damaged; nothing was restored")
		}
		defer clear(plain)
	}
	dec := json.NewDecoder(bytes.NewReader(plain))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&b); err != nil {
		return StateBackup{}, errors.New("this is not a runner state backup from this program")
	}
	if err := dec.Decode(new(json.RawMessage)); err != io.EOF {
		return StateBackup{}, errors.New("the backup has trailing data; nothing was restored")
	}
	if IsLegacyStateBackup(data) != (b.Format == stateBackupV1) {
		return StateBackup{}, errors.New("this is not a runner state backup from this program")
	}
	return b, validateBackup(b)
}

// validateBackup checks every entry before anything is applied: formats,
// checksums, runner settings, names, owners, recorded paths, roles, and that
// saved permissions and rights belong to a user one of its runners uses.
func validateBackup(b StateBackup) error {
	switch b.Format {
	case stateBackupV1:
		if b.Checksum != b.sum() {
			return errors.New("the backup was changed or damaged after it was made; nothing was restored")
		}
		if b.Priors != nil || b.Rights != nil {
			return errors.New("a version 1 backup cannot hold saved permissions; nothing was restored")
		}
	case stateBackupV2:
		if b.Checksum != "" {
			return errors.New("the backup was changed after it was made; nothing was restored")
		}
	default:
		return errors.New("this is not a runner state backup from this program; nothing was restored")
	}
	bad := func(what string) error { return fmt.Errorf("the backup holds %s; nothing was restored", what) }
	users, names := map[string]bool{}, map[string]bool{}
	for i, rec := range b.Records {
		if rec == nil {
			return bad(fmt.Sprintf("an empty runner journal (entry %d)", i+1))
		}
		name := rec.Request.Name
		if !runnerName.MatchString(name) || rec.Request.Validate() != nil {
			return bad(fmt.Sprintf("an invalid runner journal (%q)", name))
		}
		if names[name] {
			return bad("runner " + name + " twice")
		}
		names[name], users[rec.Request.User] = true, true
		if rec.Owner < 0 || (rec.OwnerSID != "" && !strings.HasPrefix(rec.OwnerSID, "S-1-")) {
			return bad("an invalid owner for " + name)
		}
		if rec.Workspace != "" && !cleanAbs(rec.Workspace) {
			return bad("an invalid workspace for " + name)
		}
		for _, g := range rec.Grants {
			if !slices.Contains([]string{"workspace", ReadOnly, ReadWrite}, g.Access) || !cleanAbs(g.Path) {
				return bad("an invalid folder grant for " + name)
			}
			for _, t := range g.Traverse {
				if !cleanAbs(t) {
					return bad("an invalid traversed folder for " + name)
				}
			}
		}
	}
	for _, g := range b.Policy.Grants {
		if _, ok := roleOps[g.Role]; !ok || (g.Kind != "user" && g.Kind != "group") || g.Name == "" || g.ID == "" {
			return bad("an invalid role grant")
		}
	}
	for u, priors := range b.Priors {
		if !users[u] {
			return bad("saved permissions for " + u + ", whom none of its runners use")
		}
		for p, snap := range priors {
			if !cleanAbs(p) {
				return bad("saved permissions for an invalid path")
			}
			for _, f := range snap.Files {
				if !cleanAbs(f.Path) {
					return bad("saved permissions for an invalid path")
				}
			}
		}
	}
	for u, rights := range b.Rights {
		if !users[u] {
			return bad("rights for " + u + ", whom none of its runners use")
		}
		for _, r := range rights {
			if !slices.Contains(knownRights, r) {
				return bad("an unknown OS right " + strconv.Quote(r))
			}
		}
	}
	return nil
}

// cleanAbs accepts a recorded path: absolute, clean, no control characters.
// Requested paths were checked against the full rules by Request.Validate.
func cleanAbs(p string) bool {
	return filepath.IsAbs(p) && filepath.Clean(p) == p && !strings.ContainsAny(p, "\x00\n\r")
}

// ownerHere reports whether the runner's owner is an account on this computer.
func ownerHere(rec *Record) bool {
	id := strconv.Itoa(rec.Owner)
	if rec.OwnerSID != "" {
		id = rec.OwnerSID
	}
	if rec.Owner == 0 && rec.OwnerSID == "" {
		return true // root
	}
	_, err := user.LookupId(id)
	return err == nil
}

// restoreState brings back journals that are missing here, only for runners
// whose installation still exists on this computer and whose owner is an
// account here, so a restore never claims host changes that were not made
// here. Saved permissions and recorded rights are written before the journal
// that needs them, so an interrupted restore can be run again. Existing
// journals, permissions and rights are never replaced.
func restoreState(b StateBackup) (RestoreReport, error) {
	if err := validateBackup(b); err != nil {
		return RestoreReport{}, err
	}
	r := RestoreReport{Format: b.Format, Skipped: map[string]string{}, Policy: "none"}
	for _, rec := range b.Records {
		name, u := rec.Request.Name, rec.Request.User
		if _, err := LoadRecord(name); err == nil {
			r.Skipped[name] = "already managed here; its journal was kept"
			continue
		} else if !errors.Is(err, fs.ErrNotExist) {
			r.Skipped[name] = "its journal here is damaged; remove the runner and set it up again"
			continue
		}
		if _, err := os.Stat(InstallDir(name)); err != nil {
			r.Skipped[name] = "not installed on this computer; set it up again"
			continue
		}
		if !ownerHere(rec) {
			r.Skipped[name] = "its owner is not an account on this computer"
			continue
		}
		priors, err := loadPriors(u)
		if err != nil {
			return r, err
		}
		var missing []string
		add := map[string]ACLSnapshot{}
		for _, g := range rec.Grants {
			for _, p := range append(slices.Clone(g.Traverse), g.Path) {
				if p == g.Path && g.Access == "workspace" {
					continue
				}
				if _, ok := priors[p]; ok {
					continue
				}
				if snap, ok := b.Priors[u][p]; ok {
					add[p] = snap
				} else {
					missing = append(missing, p)
				}
			}
		}
		if len(missing) > 0 {
			why := "this backup has no saved permissions for " + strings.Join(missing, ", ") + ", so removal could not restore them"
			if b.Format == stateBackupV1 {
				why = "a version 1 backup holds no saved permissions for " + strings.Join(missing, ", ") + "; make a new backup where they are still on record, or set the runner up again"
			}
			r.Skipped[name] = why
			continue
		}
		if len(add) > 0 {
			for p, snap := range add {
				priors[p] = snap
			}
			if err := savePriors(u, priors); err != nil {
				return r, fmt.Errorf("restoring %s: %w", name, err)
			}
		}
		for _, right := range b.Rights[u] {
			if err := noteAddedRight(u, right); err != nil {
				return r, fmt.Errorf("restoring %s: %w", name, err)
			}
		}
		restored := *rec // save stamps the time; leave the backup as it was
		if err := restored.save(); err != nil {
			return r, fmt.Errorf("restoring %s: %w", name, err)
		}
		r.Restored = append(r.Restored, name)
	}
	if len(b.Policy.Grants) > 0 {
		current, err := loadPolicy()
		if err != nil {
			return r, err
		}
		r.Policy = "kept"
		if len(current.Grants) == 0 {
			if err := savePolicy(b.Policy); err != nil {
				return r, err
			}
			r.Policy = "restored; run ghrunner access grant again on each role to renew sudo rules"
		}
	}
	return r, nil
}
