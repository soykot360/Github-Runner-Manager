package runnerpkg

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
	"path/filepath"
	"runtime"
	"strings"
)

const (
	maxEntries    = 40000
	maxEntryBytes = 512 << 20
	maxBundleSize = 2 << 30
)

// Stage downloads the pinned asset, prepares a private runner directory and
// checks for the required runner files. It does not execute extracted files.
func Stage(ctx context.Context, parent, goos, goarch string) (string, error) {
	asset, err := ForPlatform(goos, goarch)
	if err != nil {
		return "", err
	}
	return StageAsset(ctx, parent, asset, goos)
}

// StageAsset is Stage for a verified asset of any version (see Release).
func StageAsset(ctx context.Context, parent string, asset Asset, goos string) (string, error) {
	transport := newTransport()
	defer transport.CloseIdleConnections()
	archive, err := download(ctx, parent, asset, transport)
	if err != nil {
		return "", err
	}
	dir := filepath.Dir(archive)
	bundle := filepath.Join(dir, "runner")
	if err := extractArchive(ctx, archive, bundle, goos); err != nil {
		return "", errors.Join(err, os.RemoveAll(dir))
	}
	if err := os.Remove(archive); err != nil {
		return "", errors.Join(err, os.RemoveAll(dir))
	}
	return bundle, nil
}

type extractor struct {
	ctx      context.Context
	root     *os.Root
	entries  map[string]struct{}
	expanded int64
}

func extractArchive(ctx context.Context, archive, destination, goos string) error {
	if err := os.Mkdir(destination, 0700); err != nil {
		return err
	}
	keep := false
	defer func() {
		if !keep {
			_ = os.RemoveAll(destination)
		}
	}()
	root, err := os.OpenRoot(destination)
	if err != nil {
		return err
	}
	defer root.Close()

	e := extractor{ctx: ctx, root: root, entries: make(map[string]struct{})}
	entrypoints := []string{"config.sh", "run.sh", "bin/Runner.Listener"}
	if goos == "windows" {
		entrypoints = []string{"config.cmd", "run.cmd", "bin/Runner.Listener.exe"}
		err = e.extractZip(archive)
	} else {
		err = e.extractTar(archive)
	}
	if err != nil {
		return err
	}
	for _, name := range entrypoints {
		info, err := root.Lstat(filepath.FromSlash(name))
		// Windows file modes do not expose a POSIX owner-execute bit.
		if err != nil || !info.Mode().IsRegular() ||
			(goos != "windows" && runtime.GOOS != "windows" && info.Mode()&0100 == 0) {
			return fmt.Errorf("runner package is missing required file %s", name)
		}
	}
	keep = true
	return nil
}

func (e *extractor) extractTar(name string) error {
	file, err := os.Open(name)
	if err != nil {
		return err
	}
	defer file.Close()
	gz, err := gzip.NewReader(file)
	if err != nil {
		return err
	}
	defer gz.Close()
	stream := tar.NewReader(gz)
	for {
		header, err := stream.Next()
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return err
		}
		path := strings.TrimPrefix(header.Name, "./")
		if header.Typeflag == tar.TypeDir && (path == "." || path == "") {
			continue
		}
		switch header.Typeflag {
		case tar.TypeDir, tar.TypeReg:
			if err := e.entry(path, header.FileInfo().Mode(), header.Size, stream); err != nil {
				return err
			}
		case tar.TypeSymlink:
			if !optionalNodeAlias(path, header.Linkname) {
				return fmt.Errorf("runner archive contains an unexpected symbolic link %q", path)
			}
		default:
			return fmt.Errorf("runner archive contains an unsupported member %q", path)
		}
	}
}

func optionalNodeAlias(name, target string) bool {
	const node20 = "externals/node20/bin/"
	const node24 = "externals/node24/bin/"
	if !strings.HasPrefix(name, node20) && !strings.HasPrefix(name, node24) {
		return false
	}
	switch name[len(node20):] {
	case "corepack":
		return target == "../lib/node_modules/corepack/dist/corepack.js"
	case "npm":
		return target == "../lib/node_modules/npm/bin/npm-cli.js"
	case "npx":
		return target == "../lib/node_modules/npm/bin/npx-cli.js"
	default:
		return false
	}
}

func (e *extractor) extractZip(name string) error {
	archive, err := zip.OpenReader(name)
	if err != nil {
		return err
	}
	defer archive.Close()
	for _, item := range archive.File {
		if item.UncompressedSize64 > maxEntryBytes {
			return errors.New("runner archive member exceeds size limit")
		}
		const reparsePoint = 0x400
		if item.ExternalAttrs&reparsePoint != 0 {
			return errors.New("runner archive contains a reparse point")
		}
		if err := e.zipEntry(item); err != nil {
			return err
		}
	}
	return nil
}

func (e *extractor) zipEntry(item *zip.File) error {
	stream, err := item.Open()
	if err != nil {
		return err
	}
	defer stream.Close()
	return e.entry(item.Name, item.Mode(), int64(item.UncompressedSize64), stream)
}

func (e *extractor) entry(name string, mode fs.FileMode, size int64, data io.Reader) error {
	if err := e.ctx.Err(); err != nil {
		return err
	}
	if mode.IsDir() {
		name = strings.TrimSuffix(name, "/")
	}
	if !fs.ValidPath(name) || name == "." || strings.ContainsAny(name, "\\:\x00") {
		return fmt.Errorf("unsafe runner archive path %q", name)
	}
	local, err := filepath.Localize(name)
	if err != nil {
		return err
	}
	key := strings.ToLower(name)
	if _, exists := e.entries[key]; exists {
		return fmt.Errorf("duplicate runner archive path %q", name)
	}
	if len(e.entries) >= maxEntries || size < 0 || size > maxEntryBytes || e.expanded+size > maxBundleSize {
		return errors.New("runner archive exceeds extraction limits")
	}
	e.entries[key] = struct{}{}
	e.expanded += size
	if mode.IsDir() {
		return e.root.MkdirAll(local, 0700)
	}
	if !mode.IsRegular() {
		return fmt.Errorf("runner archive member is not a regular file %q", name)
	}
	if err := e.root.MkdirAll(filepath.Dir(local), 0700); err != nil {
		return err
	}
	file, err := e.root.OpenFile(local, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0600|mode&0100)
	if err != nil {
		return err
	}
	n, copyErr := io.Copy(file, io.LimitReader(data, size+1))
	if err := errors.Join(copyErr, file.Close()); err != nil {
		return err
	}
	if n != size {
		return errors.New("runner archive member has an unexpected size")
	}
	return nil
}
