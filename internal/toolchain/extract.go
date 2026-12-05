package toolchain

import (
	"archive/tar"
	"archive/zip"
	"compress/gzip"
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"strings"
)

const (
	maxEntry    = 1 << 30
	maxExpanded = 8 << 30
	maxEntries  = 500000
)

type extractor struct {
	ctx      context.Context
	root     *os.Root
	strip    int
	expanded int64
	count    int
}

// Extract unpacks a verified archive into the new folder dest. Every path
// stays inside dest; links must point inside it too.
func Extract(ctx context.Context, archive, format string, strip int, dest string) error {
	if err := os.Mkdir(dest, 0o755); err != nil {
		return err
	}
	root, err := os.OpenRoot(dest)
	if err != nil {
		return err
	}
	e := &extractor{ctx: ctx, root: root, strip: strip}
	switch format {
	case "tar.gz":
		err = e.tar(archive)
	case "zip":
		err = e.zip(archive)
	default:
		err = fmt.Errorf("unsupported archive format %q", format)
	}
	// Close first: Windows cannot delete a directory that is still open.
	if closeErr := root.Close(); err == nil {
		err = closeErr
	}
	if err != nil {
		if removeErr := os.RemoveAll(dest); removeErr != nil {
			err = errors.Join(err, fmt.Errorf("removing the partial extraction: %w", removeErr))
		}
	}
	return err
}

// local returns the archive path with strip leading folders removed, or "" to skip it.
func (e *extractor) local(name string) (string, error) {
	name = strings.TrimPrefix(strings.ReplaceAll(name, `\`, "/"), "./")
	name = strings.TrimSuffix(name, "/")
	if name == "" || name == "." {
		return "", nil
	}
	if !fs.ValidPath(name) || strings.ContainsAny(name, ":\x00") {
		return "", fmt.Errorf("unsafe archive path %q", name)
	}
	parts := strings.Split(name, "/")
	if len(parts) <= e.strip {
		return "", nil
	}
	return filepath.Localize(strings.Join(parts[e.strip:], "/"))
}

func (e *extractor) budget(size int64) error {
	e.count++
	e.expanded += size
	if size > maxEntry || e.expanded > maxExpanded || e.count > maxEntries {
		return errors.New("archive expands beyond the size limits")
	}
	return e.ctx.Err()
}

func (e *extractor) file(name string, mode fs.FileMode, r io.Reader, size int64) error {
	if err := e.root.MkdirAll(filepath.Dir(name), 0o755); err != nil {
		return err
	}
	f, err := e.root.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, mode.Perm()&^0o022|0o600) // never group- or world-writable
	if err != nil {
		return err
	}
	n, err := io.Copy(f, io.LimitReader(r, size+1))
	if err := errors.Join(err, f.Close()); err != nil {
		return err
	}
	if n != size {
		return fmt.Errorf("archive member %s has the wrong size", name)
	}
	return nil
}

// link creates a symbolic link whose target resolves inside the tree.
func (e *extractor) link(name, target string) error {
	if path.IsAbs(target) || filepath.IsAbs(target) || strings.Contains(target, "\x00") {
		return fmt.Errorf("archive link %s points outside the toolchain", name)
	}
	resolved := path.Join(path.Dir(filepath.ToSlash(name)), target)
	if resolved == ".." || strings.HasPrefix(resolved, "../") {
		return fmt.Errorf("archive link %s points outside the toolchain", name)
	}
	if err := e.root.MkdirAll(filepath.Dir(name), 0o755); err != nil {
		return err
	}
	return e.root.Symlink(target, name)
}

func (e *extractor) tar(archive string) error {
	f, err := os.Open(archive)
	if err != nil {
		return err
	}
	defer f.Close()
	gz, err := gzip.NewReader(f)
	if err != nil {
		return err
	}
	defer gz.Close()
	tr := tar.NewReader(gz)
	for {
		h, err := tr.Next()
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
		if err := e.budget(h.Size); err != nil {
			return err
		}
		name, err := e.local(h.Name)
		if err != nil || name == "" {
			if err != nil {
				return err
			}
			continue
		}
		switch h.Typeflag {
		case tar.TypeDir:
			err = e.root.MkdirAll(name, 0o755)
		case tar.TypeReg:
			err = e.file(name, fs.FileMode(h.Mode), tr, h.Size)
		case tar.TypeSymlink:
			err = e.link(name, h.Linkname)
		case tar.TypeLink:
			var target string
			if target, err = e.local(h.Linkname); err == nil && target != "" {
				err = e.root.Link(target, name)
			}
		case tar.TypeXGlobalHeader:
		default:
			err = fmt.Errorf("archive member %s has an unsupported type", h.Name)
		}
		if err != nil {
			return err
		}
	}
}

func (e *extractor) zip(archive string) error {
	z, err := zip.OpenReader(archive)
	if err != nil {
		return err
	}
	defer z.Close()
	for _, item := range z.File {
		if err := e.budget(int64(item.UncompressedSize64)); err != nil {
			return err
		}
		name, err := e.local(item.Name)
		if err != nil {
			return err
		}
		if name == "" {
			continue
		}
		mode := item.Mode()
		switch {
		case mode.IsDir():
			err = e.root.MkdirAll(name, 0o755)
		case mode&fs.ModeSymlink != 0:
			var r io.ReadCloser
			if r, err = item.Open(); err == nil {
				target, _ := io.ReadAll(io.LimitReader(r, 4096))
				_ = r.Close()
				err = e.link(name, string(target))
			}
		case mode.IsRegular():
			var r io.ReadCloser
			if r, err = item.Open(); err == nil {
				err = e.file(name, mode|0o644, r, int64(item.UncompressedSize64))
				_ = r.Close()
			}
		default:
			err = fmt.Errorf("archive member %s has an unsupported type", item.Name)
		}
		if err != nil {
			return err
		}
	}
	return nil
}
