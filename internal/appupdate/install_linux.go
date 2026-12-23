package appupdate

import (
	"archive/tar"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
)

func linuxExecutable(product string) string {
	if product == "desktop" {
		return "ghrunner-desktop"
	}
	return "ghrunner"
}

// RunSystemUpdate is the fixed, root-owned executable entry point invoked by
// the OS authorization tools. It resolves and verifies the release as root.
func RunSystemUpdate(ctx context.Context, current, channel, product, version, source, digest string) error {
	path, err := executablePath()
	if err != nil || path != filepath.Join("/usr/bin", linuxExecutable(product)) || os.Geteuid() != 0 {
		return errors.New("system updates require the installed package and OS authorization")
	}
	result, err := Check(ctx, current, channel, product)
	if err != nil {
		return err
	}
	if !result.MatchesReviewedUpdate(version, source, digest) {
		return errors.New("the authorized update changed. Check the current release before retrying")
	}
	_, err = Install(ctx, result, product)
	return err
}

func installPlatform(ctx context.Context, result Result, product string) (Result, error) {
	target, err := executablePath()
	if err != nil {
		return result, err
	}
	system := target == filepath.Join("/usr/bin", linuxExecutable(product))
	if system && os.Geteuid() != 0 {
		authorize := "/usr/bin/pkexec"
		if product == "cli" {
			authorize = "/usr/bin/sudo"
		}
		args := []string{target, "--system-update", result.Channel, result.Version, result.Source, result.Artifact.SHA256}
		if Unattended {
			authorize, args = "/usr/bin/sudo", append([]string{"-n", "--"}, args...)
		}
		cmd := exec.Command(authorize, args...)
		// Stdout carries the CLI's JSON result.
		cmd.Stdout, cmd.Stderr = os.Stderr, os.Stderr
		if !Unattended { // there, standard input is the other computer's request
			cmd.Stdin = os.Stdin
		}
		if err := cmd.Run(); err != nil {
			if Unattended {
				return result, fmt.Errorf("the update did not complete; it needs root or sudo without a password on that computer: %w", err)
			}
			return result, fmt.Errorf("the authorized package update did not complete: %w", err)
		}
		if product == "desktop" && !Unattended {
			if err := relaunch(target); err != nil {
				return result, errors.New("the package was updated but Desktop could not relaunch")
			}
		}
		result.Status = "installed"
		return result, nil
	}
	unlock, err := updateLock(ctx)
	if err != nil {
		return result, err
	}
	defer unlock()
	release, cleanup, err := installDownload(ctx, result)
	if err != nil {
		return result, err
	}
	defer cleanup()
	if system {
		// Let APT complete its transaction even if the window is closed.
		cmd := exec.Command("/usr/bin/apt-get", "-o", "DPkg::Lock::Timeout=60", "--no-remove", "-y", "install", release.Path)
		cmd.Env = append(os.Environ(), "DEBIAN_FRONTEND=noninteractive")
		cmd.Stdout, cmd.Stderr = os.Stderr, os.Stderr
		if err := cmd.Run(); err != nil {
			return result, fmt.Errorf("APT could not complete the verified update: %w", err)
		}
	} else {
		if err := installLinuxPortable(ctx, target, product, release); err != nil {
			return result, err
		}
	}
	release.Status, release.Path = "installed", ""
	return release, nil
}

// relaunch starts a new session so Desktop outlives the process it replaces.
func relaunch(target string) error {
	if Unattended {
		return nil
	}
	cmd := exec.Command(target)
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	return cmd.Start()
}

func installLinuxPortable(ctx context.Context, target, product string, release Result) error {
	stage, cleanup, err := stageExecutable(target, func(out io.Writer) error {
		cmd := exec.CommandContext(ctx, "/usr/bin/dpkg-deb", "--fsys-tarfile", release.Path)
		pipe, err := cmd.StdoutPipe()
		if err != nil {
			return err
		}
		if err := cmd.Start(); err != nil {
			return err
		}
		extractErr := extractNamedExecutable(tar.NewReader(pipe), "usr/bin/"+linuxExecutable(product), out)
		_, drainErr := io.Copy(io.Discard, pipe)
		return errors.Join(extractErr, drainErr, cmd.Wait())
	})
	if err != nil {
		return err
	}
	defer cleanup()
	versionArg := "version"
	if product == "desktop" {
		versionArg = "--version"
	}
	version, err := exec.CommandContext(ctx, stage, versionArg).Output()
	if err != nil || strings.TrimSpace(string(version)) != release.Version {
		return errors.New("the staged Linux executable does not match the verified release")
	}
	if product == "cli" {
		return os.Rename(stage, target)
	}
	return activateLinuxDesktop(stage, target, func() error { return relaunch(target) })
}

func activateLinuxDesktop(stage, target string, relaunch func() error) error {
	backup, err := os.CreateTemp(filepath.Dir(target), ".ghrunner-previous-")
	if err != nil {
		return err
	}
	previous := backup.Name()
	keepBackup := false
	defer func() {
		if !keepBackup {
			_ = os.Remove(previous)
		}
	}()
	if err := errors.Join(backup.Close(), os.Remove(previous)); err != nil {
		return err
	}
	if err := os.Link(target, previous); err != nil {
		return err
	}
	if err := os.Rename(stage, target); err != nil {
		return err
	}
	if err := relaunch(); err != nil {
		if restoreErr := os.Rename(previous, target); restoreErr != nil {
			keepBackup = true
			return errors.Join(fmt.Errorf("updated Desktop could not relaunch: %w", err),
				fmt.Errorf("restore the previous executable from %s: %w", previous, restoreErr))
		}
		return fmt.Errorf("updated Desktop could not relaunch; the previous executable was restored: %w", err)
	}
	return nil
}
