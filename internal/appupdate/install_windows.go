package appupdate

import (
	"archive/zip"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"syscall"

	"golang.org/x/sys/windows"
)

var windowsBinary = regexp.MustCompile(`^[A-Za-z0-9_-][A-Za-z0-9._-]*\.(?:exe|dll)$`)

func installerDirectory() string {
	local, err := windows.KnownFolderPath(windows.FOLDERID_LocalAppData, 0)
	if err != nil {
		return ""
	}
	return filepath.Join(local, "Programs", "GitHub Runner Manager")
}

// installedProduct selects the package that owns every binary in this directory,
// so the CLI never replaces DLLs under a Desktop from another release.
func installedProduct(product string) string {
	exe, err := executablePath()
	if err != nil {
		return product
	}
	dir := filepath.Dir(exe)
	if _, err := os.Stat(filepath.Join(dir, "ghrunner-desktop.exe")); err != nil {
		return product
	}
	if strings.EqualFold(dir, installerDirectory()) {
		return "desktop"
	}
	return "portable"
}

func installPlatform(ctx context.Context, result Result, product string) (Result, error) {
	exe, err := executablePath()
	if err != nil {
		return result, err
	}
	dir := filepath.Dir(exe)
	native := strings.HasSuffix(result.Artifact.Name, ".exe")
	if native && !strings.EqualFold(dir, installerDirectory()) {
		return result, errors.New("this copy was not installed by the Windows installer. Install the verified package again")
	}
	release, cleanup, err := installDownload(ctx, result)
	if err != nil {
		return result, err
	}
	defer cleanup()
	unlock, err := updateLock(ctx)
	if err != nil {
		return result, err
	}
	defer unlock()

	var names []string
	var place func() error
	if native {
		libraries, err := filepath.Glob(filepath.Join(dir, "lib*.dll"))
		if err != nil {
			return result, err
		}
		names = []string{"ghrunner.exe", "ghrunner-desktop.exe", "uninstall.exe"}
		for _, library := range libraries {
			names = append(names, filepath.Base(library))
		}
		place = func() error {
			// Not bound to ctx: a killed installer would leave a partial payload.
			if err := exec.Command(release.Path, "/S").Run(); err != nil {
				return fmt.Errorf("the verified installer did not complete: %w", err)
			}
			return verifyWindowsBinaries(ctx, dir, names, release.Version)
		}
	} else {
		stage, err := os.MkdirTemp(dir, ".ghrunner-stage-")
		if err != nil {
			return result, errors.New("could not stage the update beside the application. Check permission to write to its folder")
		}
		defer os.RemoveAll(stage)
		names, err = extractWindowsBinaries(release.Path, stage)
		if err != nil {
			return result, err
		}
		if err := verifyWindowsBinaries(ctx, stage, names, release.Version); err != nil {
			return result, err
		}
		place = func() error {
			for _, name := range names {
				if err := os.Rename(filepath.Join(stage, name), filepath.Join(dir, name)); err != nil {
					return err
				}
			}
			return nil
		}
	}
	running := strings.ToLower(filepath.Base(exe))
	if !slices.Contains(names, running) {
		return result, fmt.Errorf("the verified package does not contain %s", running)
	}
	err = replaceFiles(dir, names, func() error {
		if err := place(); err != nil {
			return err
		}
		if product == "desktop" {
			return exec.Command(exe, relaunchArgs()...).Start()
		}
		return nil
	})
	if err != nil {
		return result, err
	}
	release.Status, release.Path = "installed", ""
	return release, nil
}

func extractWindowsBinaries(archive, stage string) ([]string, error) {
	in, err := zip.OpenReader(archive)
	if err != nil {
		return nil, err
	}
	defer in.Close()
	var names []string
	var total uint64
	for _, entry := range in.File {
		name := strings.TrimPrefix(strings.ReplaceAll(entry.Name, `\`, "/"), "GitHub Runner Manager/")
		if !windowsBinary.MatchString(name) {
			continue
		}
		total += entry.UncompressedSize64
		if !entry.Mode().IsRegular() || entry.UncompressedSize64 > packageLimit || total > packageLimit || slices.Contains(names, name) {
			return nil, errors.New("the verified package contains an invalid executable")
		}
		if err := extractZipEntry(entry, filepath.Join(stage, name)); err != nil {
			return nil, err
		}
		names = append(names, name)
	}
	return names, nil
}

func extractZipEntry(entry *zip.File, path string) error {
	in, err := entry.Open()
	if err != nil {
		return err
	}
	defer in.Close()
	out, err := os.OpenFile(path, os.O_CREATE|os.O_EXCL|os.O_WRONLY, 0700)
	if err != nil {
		return err
	}
	// The reader returns an error unless the entry matches its declared size and CRC.
	_, err = io.Copy(out, in)
	return errors.Join(err, out.Close())
}

func verifyWindowsBinaries(ctx context.Context, dir string, names []string, version string) error {
	for name, arg := range map[string]string{"ghrunner.exe": "version", "ghrunner-desktop.exe": "--version"} {
		if !slices.Contains(names, name) {
			continue
		}
		cmd := exec.CommandContext(ctx, filepath.Join(dir, name), arg)
		cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: windows.CREATE_NO_WINDOW}
		got, err := cmd.Output()
		if err != nil || strings.TrimSpace(string(got)) != version {
			return fmt.Errorf("the updated %s does not match the verified release", name)
		}
	}
	return nil
}
