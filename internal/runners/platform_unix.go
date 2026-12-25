//go:build linux || darwin

package runners

import (
	"errors"
	"io/fs"
	"os"
	"os/user"
	"path/filepath"
	"regexp"
	"strconv"
	"syscall"
)

func defaultBase() string { return "/opt/github-runner-manager" }

// '%', '"' and '\\' have meaning in systemd and launchd files that list these paths.
const forbiddenPathChars = "\x00\n\r\t%\"\\"

const (
	configScript  = "config.sh"
	configCommand = "./config.sh"
)

func localPath(string) bool       { return true }
func samePath(a, b string) bool   { return a == b }
func sharedHome(name string) bool { return name == "Shared" }

// systemRoots are never granted to a runner, including anything below them.
func systemRoots() []string {
	return []string{"/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/root", "/run", "/sbin", "/sys", "/usr", "/var", "/private", "/System", "/Library", "/Applications", "/Volumes/Recovery"}
}

var homeFolders = regexp.MustCompile(`^/(home|Users)/([^/]+)`)

var privateHomeFolders = []string{".ssh", ".gnupg", ".config", ".local/share", "Library", ".docker", ".aws", ".kube", ".netrc"}

func privileged() bool    { return os.Geteuid() == 0 }
func currentOwner() int   { return os.Geteuid() }
func ownerSID(int) string { return "" }

// ownerUser is the person a runner was set up for, or nil when unknown.
func ownerUser(rec *Record) *user.User {
	u, err := user.LookupId(strconv.Itoa(rec.Owner))
	if err != nil || rec.Owner == 0 {
		return nil
	}
	return u
}

func sameUser(a Account, u *user.User) bool { return strconv.Itoa(a.UID) == u.Uid }

// ownedByAdminOr reports whether a folder belongs to root or to owner.
func ownedByAdminOr(_ string, info fs.FileInfo, owner *user.User) bool {
	uid := ownerOf(info)
	return owner == nil || uid == 0 || strconv.Itoa(uid) == owner.Uid
}

// sharedOwner owns the shared runner files; tests change it.
var sharedOwner = 0

func giveTo(path string, a Account) error { return os.Chown(path, a.UID, a.GID) }

// openPlain opens a file somebody else controls: never through a link, and
// without waiting for the other end if it became a pipe.
func openPlain(path string) (*os.File, error) {
	return os.OpenFile(path, os.O_RDONLY|syscall.O_NOFOLLOW|syscall.O_NONBLOCK, 0)
}

func linked(info fs.FileInfo) bool {
	st, ok := info.Sys().(*syscall.Stat_t)
	return !ok || st.Nlink > 1
}

// ownFolder reports whether a folder belongs to the runner user.
func ownFolder(info fs.FileInfo, a Account) bool { return ownerOf(info) == a.UID }

func giveFile(f *os.File, a Account) error { return f.Chown(a.UID, a.GID) }

// handedOver reports whether a staged tree already belongs to the runner user.
func handedOver(info fs.FileInfo, _ Account) bool { return ownerOf(info) != 0 }

// handOverTree hands a freshly staged, root-only tree to the runner user. The top
// folder goes last: until then the runner cannot reach inside to swap paths.
// Shared runner files stay root's. Never run this, or any recursive chown, on a
// live runner folder: it would give one runner the files every runner shares.
func handOverTree(root string, a Account) error {
	err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		if err != nil || p == root {
			return err
		}
		if info, err := d.Info(); err == nil && info.Mode().IsRegular() && ownerOf(info) == sharedOwner && shared(p) > 1 {
			return nil // a shared runner file stays root's, so no runner can change it
		}
		return os.Lchown(p, a.UID, a.GID)
	})
	if err != nil {
		return err
	}
	return os.Lchown(root, a.UID, a.GID)
}

func secureBase() error {
	if err := os.MkdirAll(Base, 0o755); err != nil {
		return err
	}
	return os.Chmod(Base, 0o755) // also repairs a base made 0711 by an earlier build
}

// secureJournalDir keeps state/journal root's and state/<uid> the owner's.
func secureJournalDir(dir string, owner int) error {
	if !privileged() {
		return nil
	}
	return errors.Join(os.Chmod(stateDir(), 0o711), os.Lchown(dir, max(owner, 0), -1), os.Chmod(dir, 0o700))
}
