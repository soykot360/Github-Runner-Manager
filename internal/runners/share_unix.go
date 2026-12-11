//go:build !windows

package runners

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
)

// Every runner of a version carries the same ~650 MB of GitHub's runner files.
// On Linux each regular file under bin and externals becomes a hard link to one
// copy per version under Base/packages. Root owns that copy and nobody can
// write it, so one runner's jobs cannot change another runner's software. Each
// runner still owns its folders, so GitHub's self-update can rename and delete
// entries there without touching the shared copy. Sharing happens only in a
// freshly staged, root-only tree, never in a runner's live folder.

// sharePackages turns sharing on; macOS keeps private copies.
var sharePackages = runtime.GOOS == "linux"

func packagesDir() string { return filepath.Join(Base, "packages") }

const shareSuffix = ".share"

// shareRunnerFiles links the regular files under dir/bin and dir/externals to
// the shared copy of version, adding to that copy the files it lacks. A file
// that differs from the shared one, or sits on another file system, stays a
// private copy.
func shareRunnerFiles(ctx context.Context, dir, version string) error {
	if version == "" || version == "." || version == ".." || strings.ContainsAny(version, `/\`) {
		return fmt.Errorf("invalid runner version %q", version)
	}
	unlock, err := waitLock(ctx, "packages.lock")
	if err != nil {
		return err
	}
	defer unlock()
	if err := os.MkdirAll(packagesDir(), 0o700); err != nil {
		return err
	}
	store := filepath.Join(packagesDir(), version)
	for _, top := range swapped {
		root := filepath.Join(dir, top)
		err := filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
			switch {
			case err != nil && p == root && errors.Is(err, fs.ErrNotExist):
				return fs.SkipDir
			case err != nil || !d.Type().IsRegular():
				return err
			case strings.HasSuffix(p, shareSuffix): // left by an interrupted run
				return os.Remove(p)
			}
			rel, err := filepath.Rel(dir, p)
			if err != nil {
				return err
			}
			return shareFile(p, filepath.Join(store, rel))
		})
		if err != nil {
			return fmt.Errorf("sharing runner %s files: %w", version, err)
		}
	}
	return nil
}

// shareFile makes path a hard link to shared, or makes path's file the shared
// one when there is none yet. Neither copy may be written afterwards.
func shareFile(path, shared string) error {
	info, err := os.Lstat(path)
	if err != nil {
		return err
	}
	mode := fs.FileMode(0o444)
	if info.Mode()&0o100 != 0 {
		mode = 0o555
	}
	existing, err := os.Lstat(shared)
	switch {
	case err == nil:
		if os.SameFile(info, existing) {
			return nil
		}
		if !existing.Mode().IsRegular() || existing.Mode().Perm() != mode || existing.Size() != info.Size() {
			return nil
		}
		same, err := sameContent(path, shared)
		if err != nil || !same {
			return err
		}
		return linkOver(shared, path)
	case !errors.Is(err, fs.ErrNotExist):
		return err
	}
	if err := os.MkdirAll(filepath.Dir(shared), 0o700); err != nil {
		return err
	}
	if err := os.Chmod(path, mode); err != nil {
		return err
	}
	return linkOver(path, shared)
}

// linkOver replaces dst with a hard link to src, atomically. When no link can
// be made it leaves dst as it is.
func linkOver(src, dst string) error {
	tmp := dst + shareSuffix
	_ = os.Remove(tmp) // left by an interrupted run
	if err := os.Link(src, tmp); err != nil {
		if errors.Is(err, syscall.EXDEV) || errors.Is(err, syscall.EMLINK) {
			return nil // another file system, or too many links: dst keeps its own copy
		}
		return err
	}
	if err := os.Rename(tmp, dst); err != nil {
		return errors.Join(err, os.Remove(tmp))
	}
	return nil
}

func sameContent(a, b string) (bool, error) {
	fa, err := os.Open(a)
	if err != nil {
		return false, err
	}
	defer fa.Close()
	fb, err := os.Open(b)
	if err != nil {
		return false, err
	}
	defer fb.Close()
	bufA, bufB := make([]byte, 64<<10), make([]byte, 64<<10)
	for {
		na, errA := io.ReadFull(fa, bufA)
		nb, errB := io.ReadFull(fb, bufB)
		endA := errors.Is(errA, io.EOF) || errors.Is(errA, io.ErrUnexpectedEOF)
		endB := errors.Is(errB, io.EOF) || errors.Is(errB, io.ErrUnexpectedEOF)
		switch {
		case errA != nil && !endA:
			return false, errA
		case errB != nil && !endB:
			return false, errB
		case na != nb || !bytes.Equal(bufA[:na], bufB[:nb]):
			return false, nil
		case endA || endB:
			return endA && endB, nil
		}
	}
}

// pruneSharedFiles deletes shared files no runner links to any more, then the
// folders that leaves empty.
func pruneSharedFiles(ctx context.Context) error {
	unlock, err := waitLock(ctx, "packages.lock")
	if err != nil {
		return err
	}
	defer unlock()
	root := packagesDir()
	var dirs []string
	err = filepath.WalkDir(root, func(p string, d fs.DirEntry, err error) error {
		switch {
		case err != nil && p == root && errors.Is(err, fs.ErrNotExist):
			return fs.SkipDir
		case err != nil:
			return err
		case d.IsDir():
			dirs = append(dirs, p)
			return nil
		}
		if shared(p) == 1 {
			return os.Remove(p)
		}
		return nil
	})
	for i := len(dirs) - 1; i > 0; i-- {
		_ = os.Remove(dirs[i]) // fails, as it should, while the folder holds files
	}
	return err
}

// shared returns the number of hard links to the regular file at p, or 0.
func shared(p string) uint64 {
	info, err := os.Lstat(p)
	if err != nil || !info.Mode().IsRegular() {
		return 0
	}
	st, ok := info.Sys().(*syscall.Stat_t)
	if !ok {
		return 0
	}
	return uint64(st.Nlink) // uint16 on macOS
}
