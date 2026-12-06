package accounts

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"io"
	"os"
	"path/filepath"
	"strings"

	"github.com/google/uuid"
	"golang.org/x/crypto/argon2"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
	cryptovault "github.com/soykot360/Github-Runner-Manager/internal/vault"
)

const (
	backupMagic   = "GRMBACK1"
	saltSize      = 16
	headerSize    = len(backupMagic) + saltSize
	maxBackupSize = 4 << 20
	maxProfiles   = 10000
)

func (p *Profiles) Backup(ctx context.Context, path string, passphrase []byte) error {
	if err := checkPassphrase(passphrase); err != nil {
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	profiles, err := p.List()
	if err != nil {
		return err
	}
	if err := validateProfiles(profiles); err != nil {
		return err
	}
	plain, err := json.Marshal(profiles)
	if err != nil {
		return err
	}
	defer clear(plain)
	if len(plain) > maxBackupSize-headerSize-28 {
		return errors.New("profile backup exceeds the size limit")
	}

	header := make([]byte, headerSize)
	copy(header, backupMagic)
	if _, err := rand.Read(header[len(backupMagic):]); err != nil {
		return err
	}
	key := backupKey(passphrase, header[len(backupMagic):])
	defer clear(key)
	sealed, err := cryptovault.Seal(key, plain, header)
	if err != nil {
		return err
	}
	if err := ctx.Err(); err != nil {
		return err
	}
	return writeBackup(path, append(header, sealed...))
}

func (p *Profiles) Restore(ctx context.Context, path string, passphrase []byte) (int, error) {
	if err := checkPassphrase(passphrase); err != nil {
		return 0, err
	}
	if err := ctx.Err(); err != nil {
		return 0, err
	}
	data, err := readBackup(path)
	if err != nil {
		return 0, err
	}
	if len(data) < headerSize+28 || string(data[:len(backupMagic)]) != backupMagic {
		return 0, errors.New("invalid or unsupported profile backup")
	}
	key := backupKey(passphrase, data[len(backupMagic):headerSize])
	defer clear(key)
	plain, err := cryptovault.Open(key, data[headerSize:], data[:headerSize])
	if err != nil {
		return 0, errors.New("backup authentication failed")
	}
	defer clear(plain)
	var profiles []state.Account
	decoder := json.NewDecoder(bytes.NewReader(plain))
	decoder.DisallowUnknownFields()
	if err := decoder.Decode(&profiles); err != nil || profiles == nil {
		return 0, errors.New("invalid profile backup contents")
	}
	if err := decoder.Decode(new(json.RawMessage)); err != io.EOF {
		return 0, errors.New("invalid trailing backup contents")
	}
	if err := validateProfiles(profiles); err != nil {
		return 0, err
	}
	return p.restoreProfiles(ctx, profiles)
}

func (p *Profiles) restoreProfiles(ctx context.Context, profiles []state.Account) (int, error) {
	current, err := p.List()
	if err != nil {
		return 0, err
	}
	identities := make(map[string]state.Account, len(current))
	for _, profile := range current {
		identities[profile.ID] = profile
	}
	add := make([]state.Account, 0, len(profiles))
	for _, profile := range profiles {
		if err := ctx.Err(); err != nil {
			return 0, err
		}
		if identity, exists := identities[profile.ID]; exists {
			if identity.GitHubID != profile.GitHubID || identity.Host != profile.Host || identity.Method != profile.Method {
				return 0, errors.New("a backup profile conflicts with an existing GitHub identity")
			}
			continue
		}
		if _, err := p.vault.Get(profile.ID); !errors.Is(err, ErrSecretMissing) {
			if err != nil {
				return 0, err
			}
			return 0, errors.New("a backup profile conflicts with an existing vault entry")
		}
		add = append(add, profile)
	}
	if err := ctx.Err(); err != nil {
		return 0, err
	}
	if len(add) > 0 {
		if err := p.db.AddAccounts(add); err != nil {
			return 0, err
		}
	}
	return len(add), nil
}

func validateProfiles(profiles []state.Account) error {
	if len(profiles) > maxProfiles {
		return errors.New("too many profiles in backup")
	}
	seen := make(map[string]struct{}, len(profiles))
	for _, profile := range profiles {
		id, err := uuid.Parse(profile.ID)
		if err != nil || id.String() != profile.ID || profile.GitHubID <= 0 ||
			strings.TrimSpace(profile.Login) == "" || len(profile.Login) > 100 ||
			strings.ContainsAny(profile.Login, "\x00\r\n") {
			return errors.New("backup contains an invalid profile")
		}
		if !NameValid(profile.DisplayName) {
			return errors.New("backup contains an invalid local profile name")
		}
		if !validProvider(profile) {
			return errors.New("backup contains an invalid account provider")
		}
		if _, exists := seen[profile.ID]; exists {
			return errors.New("backup contains a duplicate profile ID")
		}
		seen[profile.ID] = struct{}{}
	}
	return nil
}

func checkPassphrase(value []byte) error {
	if len(value) < 14 || len(value) > 1024 {
		return errors.New("backup passphrase must be between 14 and 1024 bytes")
	}
	return nil
}

func backupKey(passphrase, salt []byte) []byte {
	return argon2.IDKey(passphrase, salt, 3, 64*1024, 2, 32)
}

func writeBackup(path string, data []byte) error {
	file, err := os.CreateTemp(filepath.Dir(path), ".runner-manager-backup-*")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	_, writeErr := file.Write(data)
	syncErr := file.Sync()
	closeErr := file.Close()
	if err := errors.Join(writeErr, syncErr, closeErr); err != nil {
		return err
	}
	// Link publishes the complete file without replacing an existing destination.
	return os.Link(file.Name(), path)
}

func readBackup(path string) ([]byte, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() || info.Size() > maxBackupSize {
		return nil, errors.New("backup must be a regular file within the size limit")
	}
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	actual, err := file.Stat()
	if err != nil {
		return nil, err
	}
	if !os.SameFile(actual, info) {
		return nil, errors.New("backup changed when opened")
	}
	data, err := io.ReadAll(io.LimitReader(file, maxBackupSize+1))
	if err != nil || len(data) > maxBackupSize {
		return nil, errors.New("unable to read backup within the size limit")
	}
	return data, nil
}

// validProvider accepts the profile kinds this version can use: GitHub CLI
// sessions, personal access tokens and GitHub App installations, on
// github.com ("") or a valid Enterprise host.
func validProvider(profile state.Account) bool {
	switch profile.Method {
	case "gh":
		return validCLISelection(profile.Host, profile.Login)
	case "", MethodApp:
		if profile.Host == "" {
			return true
		}
		_, err := githubapi.NewForHost("x", profile.Host)
		return err == nil && profile.Host != "github.com"
	}
	return false
}
