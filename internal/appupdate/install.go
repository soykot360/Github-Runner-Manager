package appupdate

import (
	"archive/tar"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/gofrs/flock"
	"golang.org/x/mod/semver"
)

// MatchesReviewedUpdate binds a freshly authenticated candidate to the package
// previously selected for installation.
func (result Result) MatchesReviewedUpdate(version, source, digest string) bool {
	return result.Status == "available" && result.Artifact != nil &&
		version != "" && version == result.Version &&
		source != "" && source == result.Source &&
		digest != "" && digest == result.Artifact.SHA256
}

// Unattended is set when another computer runs this process over SSH: sudo must
// not ask for a password, and the Desktop is not started again.
var Unattended bool

// Install reuses a checked release and downloads it into a private directory.
// The platform adapter receives only bytes checked against the signed manifest.
func Install(ctx context.Context, result Result, product string) (Result, error) {
	if result.Artifact == nil || result.Status != "available" ||
		semver.Compare("v"+result.Version, "v"+result.Current) <= 0 {
		return result, errors.New("no newer verified update is available")
	}
	ctx, cancel := context.WithTimeout(ctx, 15*time.Minute)
	defer cancel()
	return installPlatform(ctx, result, product)
}

func installDownload(ctx context.Context, result Result) (Result, func(), error) {
	base, err := settingsDirectory()
	if err != nil {
		return result, func() {}, err
	}
	dir, err := os.MkdirTemp(base, "install-")
	if err != nil {
		return result, func() {}, err
	}
	cleanup := func() { _ = os.RemoveAll(dir) }
	result, err = Download(ctx, result, dir)
	if err != nil {
		cleanup()
		return result, func() {}, err
	}
	return result, cleanup, nil
}

func updateLock(ctx context.Context) (func(), error) {
	dir, err := settingsDirectory()
	if err != nil {
		return nil, err
	}
	lock := flock.New(filepath.Join(dir, "install.lock"))
	locked, err := lock.TryLockContext(ctx, 100*time.Millisecond)
	if !locked || err != nil {
		_ = lock.Close()
		return nil, fmt.Errorf("could not acquire the installation lock: %w", err)
	}
	return func() { _ = lock.Close() }, nil
}

func executablePath() (string, error) {
	exe, err := os.Executable()
	if err != nil {
		return "", err
	}
	return filepath.EvalSymlinks(exe)
}

func extractNamedExecutable(in *tar.Reader, name string, out io.Writer) error {
	for {
		entry, err := in.Next()
		if errors.Is(err, io.EOF) {
			return errors.New("the verified package does not contain the expected executable")
		}
		if err != nil {
			return err
		}
		if strings.TrimPrefix(entry.Name, "./") != name {
			continue
		}
		if entry.Typeflag != tar.TypeReg || entry.Size <= 0 || entry.Size > packageLimit {
			return errors.New("the executable in the verified package is invalid")
		}
		_, err = io.CopyN(out, in, entry.Size)
		return err
	}
}

func stageExecutable(target string, write func(io.Writer) error) (string, func(), error) {
	file, err := os.CreateTemp(filepath.Dir(target), ".ghrunner-executable-")
	if err != nil {
		return "", func() {}, err
	}
	cleanup := func() { _ = os.Remove(file.Name()) }
	err = errors.Join(write(file), file.Chmod(0755), file.Close())
	if err != nil {
		cleanup()
		return "", func() {}, err
	}
	return file.Name(), cleanup, nil
}

const previousDirectory = ".ghrunner-previous"

// replaceFiles moves the named files aside before install writes new ones.
// Windows allows renaming a loaded executable but not overwriting or deleting
// it, so the previous files remain until the next update.
func replaceFiles(dir string, names []string, install func() error) (err error) {
	previous := filepath.Join(dir, previousDirectory)
	if err := os.RemoveAll(previous); err != nil {
		return errors.New("files from the previous update are still in use. Close other GitHub Runner Manager windows and commands, then retry")
	}
	if err := os.Mkdir(previous, 0700); err != nil {
		return err
	}
	moved := make(map[string]bool)
	attempted := 0
	defer func() {
		if err == nil {
			return
		}
		for _, name := range names[:attempted] {
			var restore error
			if moved[name] {
				restore = os.Rename(filepath.Join(previous, name), filepath.Join(dir, name))
			} else if restore = os.Remove(filepath.Join(dir, name)); errors.Is(restore, os.ErrNotExist) {
				restore = nil
			}
			if restore != nil {
				err = errors.Join(err, fmt.Errorf("restore the previous files from %s: %w", previous, restore))
			}
		}
	}()
	for _, name := range names {
		err := moveAside(filepath.Join(dir, name), filepath.Join(previous, name))
		if err != nil && !errors.Is(err, os.ErrNotExist) {
			return err
		}
		moved[name] = err == nil
		attempted++
	}
	return install()
}

// moveAside renames, waiting up to two seconds while another process (on
// Windows typically an antivirus scan) holds the file open without sharing.
func moveAside(from, to string) error {
	err := os.Rename(from, to)
	for i := 0; i < 20 && err != nil && heldOpen(err); i++ {
		time.Sleep(100 * time.Millisecond)
		err = os.Rename(from, to)
	}
	return err
}
