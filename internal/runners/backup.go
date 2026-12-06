package runners

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"time"
)

// StateBackup holds what the manager knows about the runners on this
// computer: each journal (request, what setup created, the folder access it
// replaced) and the access policy. It holds no secrets: runner registration
// credentials stay with the runner, so a lost runner is set up again rather
// than restored.
type StateBackup struct {
	Format   string       `json:"format"`
	Created  time.Time    `json:"created"`
	Host     string       `json:"host"`
	Records  []*Record    `json:"records"`
	Policy   accessPolicy `json:"access_policy"`
	Checksum string       `json:"checksum"` // SHA-256 of the backup with this field empty
}

// RestoreReport says what a restore did with each runner.
type RestoreReport struct {
	Restored []string          `json:"restored"`
	Skipped  map[string]string `json:"skipped,omitempty"` // runner: why
	Policy   string            `json:"access_policy"`     // restored, kept or none
}

const stateBackupFormat = "ghrunner-state/1"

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
	b := StateBackup{Format: stateBackupFormat, Created: time.Now().UTC(), Host: host, Records: records, Policy: policy}
	b.Checksum = b.sum()
	return b, nil
}

// restoreState brings back journals that are missing here, only for runners
// whose installation still exists on this computer, so a restore never claims
// host changes that were not made here. Existing journals are never replaced.
func restoreState(b StateBackup) (RestoreReport, error) {
	if b.Format != stateBackupFormat {
		return RestoreReport{}, errors.New("this is not a runner state backup from this program")
	}
	if b.Checksum != b.sum() {
		return RestoreReport{}, errors.New("the backup was changed or damaged after it was made; nothing was restored")
	}
	r := RestoreReport{Skipped: map[string]string{}, Policy: "none"}
	for _, rec := range b.Records {
		name := rec.Request.Name
		if rec.Request.Validate() != nil || !runnerName.MatchString(name) {
			return RestoreReport{}, fmt.Errorf("the backup holds an invalid runner journal (%q); nothing was restored", name)
		}
	}
	for _, rec := range b.Records {
		name := rec.Request.Name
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
