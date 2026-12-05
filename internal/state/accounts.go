// Package state stores manager metadata in SQLCipher.
package state

/*
#cgo pkg-config: sqlcipher
#include <sqlite3.h>
#include <stdlib.h>

int sqlite3_key(sqlite3 *db, const void *key, int length);
int sqlite3_rekey(sqlite3 *db, const void *key, int length);
static int bind_text(sqlite3_stmt *stmt, int index, const char *value, int length) {
	return sqlite3_bind_text(stmt, index, value, length, SQLITE_TRANSIENT);
}
*/
import "C"

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"unsafe"
)

type Account struct {
	ID          string `json:"id"`
	Login       string `json:"login"`
	GitHubID    int64  `json:"github_id"`
	Host        string `json:"host,omitempty"`
	Method      string `json:"method,omitempty"`
	DisplayName string `json:"display_name,omitempty"`
	Default     bool   `json:"default,omitempty"`
}

type DB struct {
	mu sync.Mutex
	db *C.sqlite3
}

const profileMigration = `
ALTER TABLE accounts ADD COLUMN host TEXT NOT NULL DEFAULT '';
ALTER TABLE accounts ADD COLUMN method TEXT NOT NULL DEFAULT '';
PRAGMA user_version = 2;
`

const accountPreferences = `
ALTER TABLE accounts ADD COLUMN display_name TEXT NOT NULL DEFAULT '';
ALTER TABLE accounts ADD COLUMN is_default INTEGER NOT NULL DEFAULT 0 CHECK (is_default IN (0, 1));
CREATE UNIQUE INDEX accounts_one_default ON accounts(is_default) WHERE is_default = 1;
PRAGMA user_version = 3;
`

const accountSchema = `
CREATE TABLE accounts (
	id TEXT PRIMARY KEY NOT NULL,
	login TEXT NOT NULL,
	github_id INTEGER NOT NULL CHECK (github_id > 0)
) STRICT;
PRAGMA user_version = 1;
`

func Open(path string, key []byte) (*DB, error) {
	if len(key) != 32 {
		return nil, errors.New("SQLCipher requires a 32-byte database key")
	}
	if path == "" || strings.ContainsRune(path, 0) {
		return nil, errors.New("invalid database path")
	}
	parent, err := filepath.EvalSymlinks(filepath.Dir(path))
	if err != nil {
		return nil, err
	}
	path = filepath.Join(parent, filepath.Base(path))
	// SQLite uses the database mode when creating its journals.
	file, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600)
	if err == nil {
		if err := file.Close(); err != nil {
			return nil, err
		}
	} else if !errors.Is(err, os.ErrExist) {
		return nil, err
	}
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, errors.New("database path is not a regular file")
	}

	name := C.CString(path)
	defer C.free(unsafe.Pointer(name))
	d := &DB{}
	flags := C.SQLITE_OPEN_READWRITE | C.SQLITE_OPEN_NOFOLLOW
	if rc := C.sqlite3_open_v2(name, &d.db, C.int(flags), nil); rc != C.SQLITE_OK {
		d.Close()
		return nil, databaseError("open", rc)
	}
	if err := d.initialize(key); err != nil {
		d.Close()
		return nil, err
	}
	return d, nil
}

func (d *DB) initialize(key []byte) error {
	if rc := C.sqlite3_key(d.db, unsafe.Pointer(&key[0]), C.int(len(key))); rc != C.SQLITE_OK {
		return databaseError("set encryption key", rc)
	}
	C.sqlite3_busy_timeout(d.db, 5000)
	version, err := d.prepare("PRAGMA cipher_version")
	if err != nil {
		return err
	}
	isCipher := C.sqlite3_step(version) == C.SQLITE_ROW && strings.HasPrefix(textColumn(version, 0), "4.")
	C.sqlite3_finalize(version)
	if !isCipher {
		return errors.New("SQLCipher 4 is required")
	}
	if err := d.exec("PRAGMA temp_store = MEMORY; PRAGMA trusted_schema = OFF; BEGIN IMMEDIATE"); err != nil {
		return err
	}
	defer d.exec("ROLLBACK")
	schema, err := d.prepare("PRAGMA user_version")
	if err != nil {
		return err
	}
	rc := C.sqlite3_step(schema)
	current := C.sqlite3_column_int(schema, 0)
	C.sqlite3_finalize(schema)
	if rc != C.SQLITE_ROW {
		return databaseError("read schema version", rc)
	}
	switch current {
	case 0:
		if err := d.exec(accountSchema); err != nil {
			return err
		}
		fallthrough
	case 1:
		if err := d.exec(profileMigration); err != nil {
			return err
		}
		fallthrough
	case 2:
		if err := d.exec(accountPreferences); err != nil {
			return err
		}
	case 3:
	default:
		return fmt.Errorf("unsupported database schema version %d", int(current))
	}
	return d.exec("COMMIT")
}

// Rekey re-encrypts the whole database with a new 32-byte key.
func (d *DB) Rekey(key []byte) error {
	if len(key) != 32 {
		return errors.New("SQLCipher requires a 32-byte database key")
	}
	if rc := C.sqlite3_rekey(d.db, unsafe.Pointer(&key[0]), C.int(len(key))); rc != C.SQLITE_OK {
		return databaseError("change encryption key", rc)
	}
	return d.Check()
}

func (d *DB) Close() error {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.db == nil {
		return nil
	}
	if rc := C.sqlite3_close(d.db); rc != C.SQLITE_OK {
		return databaseError("close", rc)
	}
	d.db = nil
	return nil
}

func (d *DB) Check() error {
	d.mu.Lock()
	defer d.mu.Unlock()
	cipher, err := d.prepare("PRAGMA cipher_integrity_check")
	if err != nil {
		return err
	}
	rc := C.sqlite3_step(cipher)
	C.sqlite3_finalize(cipher)
	switch rc {
	case C.SQLITE_ROW:
		return errors.New("SQLCipher detected a damaged or unauthenticated database page")
	case C.SQLITE_DONE:
	default:
		return databaseError("verify encrypted pages", rc)
	}

	physical, err := d.prepare("PRAGMA integrity_check")
	if err != nil {
		return err
	}
	defer C.sqlite3_finalize(physical)
	if rc := C.sqlite3_step(physical); rc != C.SQLITE_ROW {
		return databaseError("verify database structure", rc)
	}
	if textColumn(physical, 0) != "ok" {
		return errors.New("SQLCipher reported a database structure error")
	}
	return nil
}

func (d *DB) AddAccount(account Account) error {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.insertAccount(account)
}

func (d *DB) AddAccounts(accounts []Account) error {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.db == nil {
		return errors.New("database is closed")
	}
	if err := d.exec("BEGIN IMMEDIATE"); err != nil {
		return err
	}
	defer d.exec("ROLLBACK")
	for _, account := range accounts {
		if err := d.insertAccount(account); err != nil {
			return err
		}
	}
	return d.exec("COMMIT")
}

func (d *DB) insertAccount(account Account) error {
	if account.ID == "" || account.Login == "" || account.GitHubID <= 0 {
		return errors.New("account ID, login and GitHub identity are required")
	}
	stmt, err := d.prepare("INSERT INTO accounts(id, login, github_id, host, method, display_name) VALUES(?, ?, ?, ?, ?, ?)")
	if err != nil {
		return err
	}
	defer C.sqlite3_finalize(stmt)
	if err := bindText(stmt, 1, account.ID); err != nil {
		return err
	}
	if err := bindText(stmt, 2, account.Login); err != nil {
		return err
	}
	if rc := C.sqlite3_bind_int64(stmt, 3, C.sqlite3_int64(account.GitHubID)); rc != C.SQLITE_OK {
		return databaseError("bind GitHub ID", rc)
	}
	if err := bindText(stmt, 4, account.Host); err != nil {
		return err
	}
	if err := bindText(stmt, 5, account.Method); err != nil {
		return err
	}
	if err := bindText(stmt, 6, account.DisplayName); err != nil {
		return err
	}
	if rc := C.sqlite3_step(stmt); rc != C.SQLITE_DONE {
		return databaseError("add account", rc)
	}
	return nil
}

func (d *DB) Accounts() ([]Account, error) {
	d.mu.Lock()
	defer d.mu.Unlock()
	stmt, err := d.prepare("SELECT id, login, github_id, host, method, display_name, is_default FROM accounts ORDER BY login, id")
	if err != nil {
		return nil, err
	}
	defer C.sqlite3_finalize(stmt)
	accounts := make([]Account, 0)
	for {
		switch rc := C.sqlite3_step(stmt); rc {
		case C.SQLITE_DONE:
			return accounts, nil
		case C.SQLITE_ROW:
			accounts = append(accounts, Account{
				ID: textColumn(stmt, 0), Login: textColumn(stmt, 1),
				GitHubID: int64(C.sqlite3_column_int64(stmt, 2)),
				Host:     textColumn(stmt, 3), Method: textColumn(stmt, 4),
				DisplayName: textColumn(stmt, 5), Default: C.sqlite3_column_int(stmt, 6) == 1,
			})
		default:
			return nil, databaseError("list accounts", rc)
		}
	}
}

func (d *DB) RenameAccount(id, name string) error {
	d.mu.Lock()
	defer d.mu.Unlock()
	return d.updateAccount("UPDATE accounts SET display_name = ? WHERE id = ?", name, id)
}

func (d *DB) SetDefaultAccount(id string) error {
	d.mu.Lock()
	defer d.mu.Unlock()
	if d.db == nil {
		return errors.New("database is closed")
	}
	if err := d.exec("BEGIN IMMEDIATE"); err != nil {
		return err
	}
	defer d.exec("ROLLBACK")
	if err := d.exec("UPDATE accounts SET is_default = 0 WHERE is_default = 1"); err != nil {
		return err
	}
	if id != "" {
		if err := d.updateAccount("UPDATE accounts SET is_default = 1 WHERE id = ?", id); err != nil {
			return err
		}
	}
	return d.exec("COMMIT")
}

func (d *DB) updateAccount(query string, values ...string) error {
	stmt, err := d.prepare(query)
	if err != nil {
		return err
	}
	defer C.sqlite3_finalize(stmt)
	for index, value := range values {
		if err := bindText(stmt, C.int(index+1), value); err != nil {
			return err
		}
	}
	if rc := C.sqlite3_step(stmt); rc != C.SQLITE_DONE {
		return databaseError("update account", rc)
	}
	if C.sqlite3_changes(d.db) == 0 {
		return errors.New("account not found")
	}
	return nil
}

func (d *DB) RemoveAccount(id string) error {
	d.mu.Lock()
	defer d.mu.Unlock()
	stmt, err := d.prepare("DELETE FROM accounts WHERE id = ?")
	if err != nil {
		return err
	}
	defer C.sqlite3_finalize(stmt)
	if err := bindText(stmt, 1, id); err != nil {
		return err
	}
	if rc := C.sqlite3_step(stmt); rc != C.SQLITE_DONE {
		return databaseError("remove account", rc)
	}
	if C.sqlite3_changes(d.db) == 0 {
		return errors.New("account not found")
	}
	return nil
}

func (d *DB) prepare(sql string) (*C.sqlite3_stmt, error) {
	if d.db == nil {
		return nil, errors.New("database is closed")
	}
	var stmt *C.sqlite3_stmt
	query := C.CString(sql)
	defer C.free(unsafe.Pointer(query))
	if rc := C.sqlite3_prepare_v2(d.db, query, -1, &stmt, nil); rc != C.SQLITE_OK {
		return nil, databaseError("prepare statement", rc)
	}
	return stmt, nil
}

func (d *DB) exec(sql string) error {
	query := C.CString(sql)
	defer C.free(unsafe.Pointer(query))
	if rc := C.sqlite3_exec(d.db, query, nil, nil, nil); rc != C.SQLITE_OK {
		return databaseError("execute statement", rc)
	}
	return nil
}

func bindText(stmt *C.sqlite3_stmt, index C.int, value string) error {
	valueC := C.CString(value)
	defer C.free(unsafe.Pointer(valueC))
	if rc := C.bind_text(stmt, index, valueC, C.int(len(value))); rc != C.SQLITE_OK {
		return databaseError("bind text", rc)
	}
	return nil
}

func textColumn(stmt *C.sqlite3_stmt, index C.int) string {
	return C.GoStringN((*C.char)(unsafe.Pointer(C.sqlite3_column_text(stmt, index))), C.sqlite3_column_bytes(stmt, index))
}

func databaseError(operation string, rc C.int) error {
	return fmt.Errorf("SQLCipher %s: %s (%d)", operation, C.GoString(C.sqlite3_errstr(rc)), int(rc))
}
