//go:build windows

package runners

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/user"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"

	"golang.org/x/sys/windows"
)

func defaultBase() string {
	data, err := windows.KnownFolderPath(windows.FOLDERID_ProgramData, 0)
	if err != nil {
		data = `C:\ProgramData`
	}
	return filepath.Join(data, "github-runner-manager")
}

// Characters Windows forbids in names, plus '%' and '"', which cmd.exe expands or splits on.
const forbiddenPathChars = "\x00\n\r\t%\"*?<>|"

const (
	configScript  = "config.cmd"
	configCommand = "config.cmd"
)

var drivePath = regexp.MustCompile(`^[A-Za-z]:\\`)

// localPath accepts drive paths only: no UNC shares, device paths or alternate data streams.
func localPath(p string) bool {
	return drivePath.MatchString(p) && !strings.Contains(p[2:], ":")
}

func samePath(a, b string) bool { return strings.EqualFold(a, b) }

func sharedHome(name string) bool {
	switch strings.ToLower(name) {
	case "public", "default", "default user", "all users":
		return true
	}
	return false
}

func systemRoots() []string {
	var roots []string
	for _, id := range []*windows.KNOWNFOLDERID{windows.FOLDERID_Windows, windows.FOLDERID_ProgramFiles, windows.FOLDERID_ProgramFilesX86, windows.FOLDERID_ProgramData} {
		if p, err := windows.KnownFolderPath(id, 0); err == nil {
			roots = append(roots, p)
		}
	}
	drive := os.Getenv("SystemDrive")
	if len(drive) != 2 || drive[1] != ':' {
		drive = "C:"
	}
	for _, p := range []string{`$Recycle.Bin`, `System Volume Information`, `Recovery`, `Boot`, `Users\Default`, `Users\All Users`} {
		roots = append(roots, drive+`\`+p)
	}
	return roots
}

var homeFolders = regexp.MustCompile(`(?i)^[a-z]:\\(users)\\([^\\]+)`)

var privateHomeFolders = []string{".ssh", ".gnupg", ".config", "AppData", ".docker", ".aws", ".kube", ".netrc", "_netrc"}

func privileged() bool { return windows.GetCurrentProcessToken().IsElevated() }

// helperOwnerSID is the SID of the person the elevated helper acts for. The
// helper reads it from the requesting process; elsewhere it is this process's user.
var helperOwnerSID string

func currentSID() string {
	u, err := windows.GetCurrentProcessToken().GetTokenUser()
	if err != nil {
		return ""
	}
	return u.User.Sid.String()
}

// rid is the last part of a SID, which the shared code keeps as an owner ID.
func rid(sid string) int {
	n, err := strconv.Atoi(sid[strings.LastIndexByte(sid, '-')+1:])
	if err != nil {
		return -1
	}
	return n
}

func ownerSIDValue() string {
	if helperOwnerSID != "" {
		return helperOwnerSID
	}
	return currentSID()
}

func currentOwner() int { return rid(ownerSIDValue()) }

func ownerSID(owner int) string {
	if sid := ownerSIDValue(); rid(sid) == owner {
		return sid
	}
	return ""
}

func ownerUser(rec *Record) *user.User {
	if rec.OwnerSID == "" {
		return nil
	}
	u, err := user.LookupId(rec.OwnerSID)
	if err != nil {
		return nil
	}
	return u
}

func sameUser(a Account, u *user.User) bool { return a.SID != "" && strings.EqualFold(a.SID, u.Uid) }

func ownedByAdminOr(path string, _ fs.FileInfo, owner *user.User) bool {
	sid, err := ownerSIDOf(path)
	if err != nil {
		return false
	}
	return trustedOwners[sid] || owner == nil || strings.EqualFold(sid, owner.Uid)
}

// giveTo lets the runner user change a folder the manager made, and only them.
func giveTo(path string, a Account) error { return protectFolder(path, a.SID, maskModify) }

func openPlain(path string) (*os.File, error) { return os.Open(path) }

func linked(fs.FileInfo) bool { return false } // Windows lets nobody link to a file they can't write

func ownFolder(fs.FileInfo, Account) bool { return true } // only folders below the app's own are cleaned

func giveFile(f *os.File, a Account) error { return giveTo(f.Name(), a) }

// handOverTree gives a staged runner to its user; children inherit the change.
func handOverTree(root string, a Account) error { return giveTo(root, a) }

func handedOver(fs.FileInfo, Account) bool { return false } // reapplying is cheap and idempotent

// secureJournalDir keeps state\journal for administrators and state\<rid>
// readable by its owner as well.
func secureJournalDir(dir string, owner int) error {
	if !privileged() {
		return nil
	}
	// Like 0711 with 0644 files on Unix: users may read files directly in
	// state/ (toolchains.json) but not list it; they reach their own folder by
	// bypass traverse checking. Base's inherited grant would let them list it.
	if err := setExplicitACEs(stateDir(), []string{"(A;OICI;FA;;;SY)", "(A;OICI;FA;;;BA)", "(A;OIIO;FR;;;BU)"}, true); err != nil {
		return err
	}
	if owner < 0 {
		return protectFolder(dir, "", "")
	}
	return protectFolder(dir, ownerSID(owner), maskRead)
}

// secureBase creates the manager's folder before anything else is written
// there: ProgramData lets every user create folders, so the folder must be
// private from the moment it exists, with runner users allowed to read.
func secureBase() error {
	if !privileged() {
		return errors.New("only the administrator helper changes runner state")
	}
	if err := createProtected(Base, "(A;OICI;"+maskRead+";;;BU)"); err != nil {
		return err
	}
	return setExplicitACEs(Base, []string{"(A;OICI;FA;;;SY)", "(A;OICI;FA;;;BA)", "(A;OICI;" + maskRead + ";;;BU)"}, true)
}

// secureDir makes a workspace the runner user's alone. An existing folder
// must already belong to that user and must not be a link or junction.
func secureDir(path string, a Account, created bool) error {
	info, err := os.Lstat(path)
	if err != nil {
		return err
	}
	if !info.IsDir() || info.Mode()&(fs.ModeSymlink|fs.ModeIrregular) != 0 {
		return fmt.Errorf("%s must be a folder, not a link or junction", path)
	}
	if !created {
		sid, err := ownerSIDOf(path)
		if err != nil {
			return err
		}
		if !strings.EqualFold(sid, a.SID) {
			return fmt.Errorf("workspace %s already exists and belongs to someone else; choose a new folder name", path)
		}
	}
	return giveTo(path, a)
}

func ownerOf(fs.FileInfo) int { return -1 }

var errNotLocal = errors.New("use a local account of this computer, not a domain or Microsoft account")

// Windows has no sudo: only administrators can authorize the helper, and the
// access policy narrows or widens what each of them may do.
func sudoersPath() string                               { return "" }
func applySudoers(context.Context, []AccessGrant) error { return nil }
