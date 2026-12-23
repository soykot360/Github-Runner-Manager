package appupdate

import (
	"archive/tar"
	"compress/gzip"
	"context"
	"debug/macho"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"time"

	"golang.org/x/sys/unix"
)

const bundleName = "GitHub Runner Manager.app"
const bundleID = "io.github.soykot360.GitHubRunnerManager"

func installedBundle() string {
	exe, err := executablePath()
	if err != nil || filepath.Base(exe) != "ghrunner-desktop" {
		return ""
	}
	bundle := filepath.Dir(filepath.Dir(filepath.Dir(exe)))
	if exe != filepath.Join(bundle, "Contents", "MacOS", "ghrunner-desktop") || filepath.Base(bundle) != bundleName {
		return ""
	}
	home, err := os.UserHomeDir()
	dir := filepath.Dir(bundle)
	if dir == "/Applications" || err == nil && dir == filepath.Join(home, "Applications") {
		return bundle
	}
	return ""
}

func installPlatform(ctx context.Context, result Result, product string) (Result, error) {
	bundle := installedBundle()
	if product == "desktop" && bundle == "" {
		return result, errors.New("run GitHub Runner Manager from Applications or your personal Applications folder")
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
	if product == "desktop" {
		err = installMacBundle(ctx, bundle, release, func() error {
			if Unattended {
				return nil
			}
			return exec.CommandContext(ctx, "/usr/bin/open", "-n", bundle).Run()
		})
	} else {
		err = installMacCLI(ctx, release)
	}
	if err != nil {
		return result, err
	}
	release.Status, release.Path = "installed", ""
	return release, nil
}

func installMacBundle(ctx context.Context, bundle string, release Result, relaunch func() error) error {
	work, err := os.MkdirTemp(filepath.Dir(bundle), ".ghrunner-update-")
	if err != nil {
		return errors.New("could not stage the update beside the installed app. Check permission to write to Applications")
	}
	remove := true
	defer func() {
		if remove {
			_ = os.RemoveAll(work)
		}
	}()
	mount := filepath.Join(work, "image")
	if err := os.Mkdir(mount, 0700); err != nil {
		return err
	}
	if err := exec.CommandContext(ctx, "/usr/bin/hdiutil", "attach", "-readonly", "-nobrowse", "-noautoopen", "-mountpoint", mount, release.Path).Run(); err != nil {
		return errors.New("macOS could not mount the verified update image")
	}
	stage := filepath.Join(work, bundleName)
	copyErr := exec.CommandContext(ctx, "/usr/bin/ditto", filepath.Join(mount, bundleName), stage).Run()
	detach, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	if err := exec.CommandContext(detach, "/usr/bin/hdiutil", "detach", mount).Run(); err != nil {
		remove = false
		return errors.New("macOS could not eject the update image. The installed app was left in place")
	}
	if copyErr != nil {
		return errors.New("macOS could not stage the application bundle")
	}
	if err := validateMacBundle(ctx, stage, release.Version); err != nil {
		return err
	}
	if err := validateMacBundle(ctx, bundle, release.Current); err != nil {
		return fmt.Errorf("the installed app changed before replacement: %w", err)
	}
	if err := activateBundle(stage, bundle, relaunch); err != nil {
		if errors.Is(err, errKeepBackup) {
			remove = false
		}
		return err
	}
	return nil
}

var errKeepBackup = errors.New("automatic rollback failed")

func activateBundle(stage, installed string, relaunch func() error) error {
	if err := unix.RenameatxNp(unix.AT_FDCWD, stage, unix.AT_FDCWD, installed, unix.RENAME_SWAP); err != nil {
		return fmt.Errorf("could not replace the app atomically: %w", err)
	}
	if err := relaunch(); err != nil {
		if restore := unix.RenameatxNp(unix.AT_FDCWD, stage, unix.AT_FDCWD, installed, unix.RENAME_SWAP); restore != nil {
			return fmt.Errorf("%w; the previous app is available at %s", errKeepBackup, stage)
		}
		return errors.New("macOS could not relaunch the update. The previous app was restored")
	}
	return nil
}

func validateMacBundle(ctx context.Context, bundle, version string) error {
	info, err := os.Lstat(bundle)
	if err != nil || !info.IsDir() {
		return errors.New("expected a regular macOS app bundle")
	}
	for field, expected := range map[string]string{"CFBundleIdentifier": bundleID, "CFBundleExecutable": "ghrunner-desktop", "RunnerManagerVersion": version} {
		data, err := exec.CommandContext(ctx, "/usr/libexec/PlistBuddy", "-c", "Print :"+field, filepath.Join(bundle, "Contents", "Info.plist")).Output()
		if err != nil || strings.TrimSpace(string(data)) != expected {
			return fmt.Errorf("macOS bundle metadata does not match %s", field)
		}
	}
	if err := exec.CommandContext(ctx, "/usr/bin/codesign", "--verify", "--deep", "--strict", bundle).Run(); err != nil {
		return errors.New("macOS rejected the application bundle signature")
	}
	return verifyMacExecutable(filepath.Join(bundle, "Contents", "MacOS", "ghrunner-desktop"))
}

func verifyMacExecutable(path string) error {
	f, err := macho.Open(path)
	if err != nil {
		return errors.New("macOS update contains an unreadable executable")
	}
	defer f.Close()
	expected := macho.CpuAmd64
	if runtime.GOARCH == "arm64" {
		expected = macho.CpuArm64
	}
	if f.Cpu != expected {
		return errors.New("the macOS update executable uses a different architecture")
	}
	return nil
}

func installMacCLI(ctx context.Context, release Result) error {
	path, err := executablePath()
	if err != nil {
		return err
	}
	stage, cleanup, err := stageExecutable(path, func(dst io.Writer) error {
		in, err := os.Open(release.Path)
		if err != nil {
			return err
		}
		defer in.Close()
		stream, err := gzip.NewReader(in)
		if err != nil {
			return err
		}
		defer stream.Close()
		return extractNamedExecutable(tar.NewReader(stream), "ghrunner-cli/ghrunner", dst)
	})
	if err != nil {
		return err
	}
	defer cleanup()
	if err := verifyMacExecutable(stage); err != nil {
		return err
	}
	if err := exec.CommandContext(ctx, "/usr/bin/codesign", "--verify", "--strict", stage).Run(); err != nil {
		return errors.New("macOS rejected the updated CLI signature")
	}
	version, err := exec.CommandContext(ctx, stage, "version").Output()
	if err != nil || strings.TrimSpace(string(version)) != release.Version {
		return errors.New("the staged CLI version does not match the verified release")
	}
	return os.Rename(stage, path)
}
