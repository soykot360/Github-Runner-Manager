// Package accounts manages local GitHub Cloud profiles and their vault references.
package accounts

import (
	"context"
	"crypto/rand"
	"encoding/base64"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"time"
	"unicode"
	"unicode/utf8"

	"github.com/gofrs/flock"
	"github.com/google/uuid"
	"github.com/zalando/go-keyring"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
)

const (
	keychainService = "io.github.soykot360.github-runner-manager"
	keyName         = "state-key-v1"
	pendingKeyName  = "state-key-v1-pending" // a new key while the database is re-keyed
)

var ErrSecretMissing = errors.New("credential missing from OS vault")

type vault interface {
	Get(string) (string, error)
	Set(string, string) error
	Delete(string) error
}

type Profiles struct {
	db     *state.DB
	vault  vault
	lock   *flock.Flock
	verify func(ctx context.Context, token string) (githubapi.User, error)
	// describeApp reads a GitHub App and its installations; tests replace it.
	describeApp func(ctx context.Context, appID int64, keyPEM []byte) (githubapi.AppInfo, []githubapi.Installation, error)
}

func Open(ctx context.Context) (*Profiles, error) {
	root, err := os.UserConfigDir()
	if err != nil {
		return nil, err
	}
	if runtime.GOOS == "windows" && filepath.IsAbs(os.Getenv("LOCALAPPDATA")) {
		root = os.Getenv("LOCALAPPDATA")
	}
	return open(ctx, filepath.Join(root, "GitHubRunnerManager"), nativeVault(keychainService))
}

func open(ctx context.Context, dir string, credentials vault) (*Profiles, error) {
	if err := os.MkdirAll(dir, 0700); err != nil {
		return nil, err
	}
	info, err := os.Lstat(dir)
	if err != nil {
		return nil, err
	}
	if !info.IsDir() || (runtime.GOOS != "windows" && info.Mode().Perm()&0077 != 0) {
		return nil, errors.New("account state requires a private directory")
	}
	lock := flock.New(filepath.Join(dir, "state.lock"))
	lockCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	locked, err := lock.TryLockContext(lockCtx, 25*time.Millisecond)
	if err != nil {
		return nil, fmt.Errorf("lock account state: %w", err)
	}
	if !locked {
		return nil, errors.New("account state is locked by another process")
	}

	db, err := openDatabase(filepath.Join(dir, "state.db"), credentials)
	if err != nil {
		return nil, errors.Join(err, lock.Close())
	}
	return &Profiles{db: db, vault: credentials, lock: lock, verify: verifyToken, describeApp: AppInstallations}, nil
}

func openDatabase(path string, credentials vault) (*state.DB, error) {
	db, err := openWithKey(path, credentials, keyName)
	pending, perr := credentials.Get(pendingKeyName)
	switch {
	case errors.Is(perr, ErrSecretMissing):
		return db, err
	case perr != nil:
		return db, errors.Join(err, perr)
	case err == nil:
		// A rotation stopped before re-keying: the current key still opens it.
		return db, credentials.Delete(pendingKeyName)
	}
	// A rotation stopped after re-keying: finish it with the new key.
	db, perr = openWithKey(path, credentials, pendingKeyName)
	if perr != nil {
		return nil, err
	}
	if err := errors.Join(credentials.Set(keyName, pending), credentials.Delete(pendingKeyName)); err != nil {
		return nil, errors.Join(err, db.Close())
	}
	return db, nil
}

// RotateKey re-encrypts the account database with a new key from the OS
// random source and replaces the key in the OS vault. An interruption at any
// point leaves a key that opens the database.
func (p *Profiles) RotateKey() error {
	key := make([]byte, 32)
	defer clear(key)
	if _, err := rand.Read(key); err != nil {
		return err
	}
	encoded := base64.RawStdEncoding.EncodeToString(key)
	if err := p.vault.Set(pendingKeyName, encoded); err != nil {
		return vaultError("store", err)
	}
	if err := p.db.Rekey(key); err != nil {
		return errors.Join(err, p.vault.Delete(pendingKeyName))
	}
	if err := p.vault.Set(keyName, encoded); err != nil {
		return vaultError("store", err) // the pending key still opens the database
	}
	return p.vault.Delete(pendingKeyName)
}

func openWithKey(path string, credentials vault, name string) (*state.DB, error) {
	encoded, err := credentials.Get(name)
	if errors.Is(err, ErrSecretMissing) {
		if _, statErr := os.Lstat(path); !errors.Is(statErr, os.ErrNotExist) {
			if statErr != nil {
				return nil, statErr
			}
			return nil, errors.New("existing encrypted database has no key in the OS vault")
		}
		key := make([]byte, 32)
		defer clear(key)
		if _, err := rand.Read(key); err != nil {
			return nil, err
		}
		if err := credentials.Set(keyName, base64.RawStdEncoding.EncodeToString(key)); err != nil {
			return nil, err
		}
		return state.Open(path, key)
	}
	if err != nil {
		return nil, err
	}
	key, err := base64.RawStdEncoding.DecodeString(encoded)
	defer clear(key)
	if err != nil {
		return nil, errors.New("OS vault contains an invalid database key")
	}
	return state.Open(path, key)
}

func (p *Profiles) Close() error {
	return errors.Join(p.db.Close(), p.lock.Close())
}

// Add saves a personal access token for github.com.
func (p *Profiles) Add(ctx context.Context, token string) (state.Account, error) {
	user, err := p.verify(ctx, token)
	if err != nil {
		return state.Account{}, err
	}
	if err := ctx.Err(); err != nil {
		return state.Account{}, err
	}
	id, err := uuid.NewRandom()
	if err != nil {
		return state.Account{}, err
	}
	account := state.Account{ID: id.String(), Login: user.Login, GitHubID: user.ID}
	return account, p.store(account, token)
}

// store saves a new profile and its secret together, leaving neither behind on failure.
func (p *Profiles) store(account state.Account, secret string) error {
	if err := p.db.AddAccount(account); err != nil {
		return err
	}
	if err := p.vault.Set(account.ID, secret); err != nil {
		// Keep the profile if vault cleanup fails so removal can be retried.
		if deleteErr := p.vault.Delete(account.ID); deleteErr != nil && !errors.Is(deleteErr, ErrSecretMissing) {
			return errors.Join(err, deleteErr)
		}
		return errors.Join(err, p.db.RemoveAccount(account.ID))
	}
	return nil
}

// Legacy explains why a profile saved by a version that managed GitHub
// Enterprise cannot be used: it belongs to an Enterprise host. The profile and
// its credential stay saved under their original identity until removed.
func Legacy(account state.Account) error {
	if account.Host == "" || account.Host == "github.com" {
		return nil
	}
	return fmt.Errorf("account %s: %w; keep it for an older version, or remove it with ghrunner account remove %s", account.Login, githubapi.RemovedHost(account.Host), account.ID)
}

func (p *Profiles) CheckState() error {
	return p.db.Check()
}

func (p *Profiles) List() ([]state.Account, error) {
	return p.db.Accounts()
}

func NameValid(name string) bool {
	return utf8.ValidString(name) && utf8.RuneCountInString(name) <= 80 &&
		strings.IndexFunc(name, func(r rune) bool { return unicode.IsControl(r) || unicode.Is(unicode.Cf, r) }) == -1
}

func (p *Profiles) Rename(id, name string) error {
	name = strings.TrimSpace(name)
	if !NameValid(name) {
		return errors.New("use up to 80 characters without control characters for the profile name")
	}
	return p.db.RenameAccount(id, name)
}

func (p *Profiles) SetDefault(id string) error {
	return p.db.SetDefaultAccount(id)
}

func (p *Profiles) Default() (string, error) {
	profiles, err := p.List()
	if err != nil {
		return "", err
	}
	for _, profile := range profiles {
		if profile.Default {
			return profile.ID, nil
		}
	}
	return "", nil
}

func (p *Profiles) find(id string) (state.Account, error) {
	items, err := p.List()
	if err != nil {
		return state.Account{}, err
	}
	for _, account := range items {
		if account.ID == id {
			return account, nil
		}
	}
	return state.Account{}, errors.New("account profile not found")
}

func (p *Profiles) Token(id string) (string, error) {
	account, err := p.find(id)
	if err != nil {
		return "", err
	}
	if account.Method == MethodApp {
		return "", errors.New("a GitHub App profile has no fixed token; it requests short-lived installation tokens")
	}
	return p.vault.Get(id)
}

// Client resolves the profile's credential using its original provider.
func (p *Profiles) Client(ctx context.Context, id string) (*githubapi.Client, error) {
	account, err := p.find(id)
	if err != nil {
		return nil, err
	}
	if err := Legacy(account); err != nil {
		return nil, err
	}
	if account.Method == "gh" {
		client, err := cliClient(ctx, account.Login)
		if err != nil {
			return nil, err
		}
		var user githubapi.User
		if err := client.Get(ctx, "/user", &user); err != nil {
			return nil, err
		}
		if user.ID != account.GitHubID {
			return nil, errors.New("GitHub CLI session no longer belongs to this profile. Reconnect the intended account")
		}
		return client, nil
	}
	secret, err := p.vault.Get(id)
	if err != nil {
		return nil, err
	}
	if account.Method == MethodApp {
		return appClient(secret)
	}
	return githubapi.New(secret)
}

func (p *Profiles) Rotate(ctx context.Context, id, token string) error {
	account, err := p.find(id)
	if err != nil {
		return err
	}
	if err := Legacy(account); err != nil {
		return err
	}
	if account.Method == "gh" {
		return errors.New("sign in again with GitHub CLI, then refresh this connection")
	}
	if account.Method == MethodApp {
		return errors.New("replace the GitHub App key with RotateAppKey")
	}
	user, err := p.verify(ctx, token)
	if err != nil {
		return err
	}
	if user.ID != account.GitHubID {
		return errors.New("credential belongs to a different GitHub identity")
	}
	return p.vault.Set(id, token)
}

func (p *Profiles) Remove(id string) error {
	account, err := p.find(id)
	if err != nil {
		return err
	}
	if account.Method == "gh" {
		return p.db.RemoveAccount(id)
	}
	if err := p.vault.Delete(id); err != nil && !errors.Is(err, ErrSecretMissing) {
		return err
	}
	return p.db.RemoveAccount(id)
}

func verifyToken(ctx context.Context, token string) (githubapi.User, error) {
	client, err := githubapi.New(token)
	if err != nil {
		return githubapi.User{}, err
	}
	var user githubapi.User
	err = client.Get(ctx, "/user", &user)
	return user, err
}

type nativeVault string

func (n nativeVault) Get(id string) (string, error) {
	token, err := keyring.Get(string(n), id)
	return token, vaultError("read", err)
}

func (n nativeVault) Set(id, token string) error {
	return vaultError("store", keyring.Set(string(n), id, token))
}

func (n nativeVault) Delete(id string) error {
	return vaultError("delete", keyring.Delete(string(n), id))
}

func vaultError(operation string, err error) error {
	switch {
	case err == nil:
		return nil
	case errors.Is(err, keyring.ErrNotFound):
		return ErrSecretMissing
	default:
		return fmt.Errorf("OS vault could not %s credential; check that the user vault is available and unlocked", operation)
	}
}
