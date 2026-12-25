package appupdate

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"runtime"
	"time"

	"github.com/gofrs/flock"
	"golang.org/x/mod/semver"

	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
)

type Preferences struct {
	Channel string `json:"channel"`
	Hours   int    `json:"hours"`
}

type savedRelease struct {
	Tag    string `json:"tag"`
	Commit string `json:"commit"`
}

type settings struct {
	Preferences
	Highest    map[string]savedRelease `json:"highest"`
	MuteAlerts bool                    `json:"mute_alerts,omitempty"` // the Desktop's notifications about runners
}

func ReadPreferences(ctx context.Context) (Preferences, error) {
	var result Preferences
	err := modifySettings(ctx, func(s *settings) (bool, error) {
		result = s.Preferences
		return false, nil
	})
	if result.Channel == "" { // never chosen: a beta would find no updates on the stable channel
		result.Channel = "stable"
		if semver.Prerelease("v"+buildinfo.Version) != "" {
			result.Channel = "beta"
		}
	}
	return result, err
}

func SetPreferences(ctx context.Context, prefs Preferences) error {
	if prefs.Channel != "stable" && prefs.Channel != "beta" ||
		prefs.Hours != 0 && prefs.Hours != 6 && prefs.Hours != 24 {
		return errors.New("select stable or beta and a 0, 6 or 24 hour interval")
	}
	return modifySettings(ctx, func(s *settings) (bool, error) {
		s.Preferences = prefs
		return true, nil
	})
}

// AlertsMuted reports whether the person turned the Desktop's notifications
// off. They are kept here because this is the app's one settings file.
func AlertsMuted(ctx context.Context) (muted bool, err error) {
	err = modifySettings(ctx, func(s *settings) (bool, error) {
		muted = s.MuteAlerts
		return false, nil
	})
	return muted, err
}

func MuteAlerts(ctx context.Context, mute bool) error {
	return modifySettings(ctx, func(s *settings) (bool, error) {
		changed := s.MuteAlerts != mute
		s.MuteAlerts = mute
		return changed, nil
	})
}

func remember(ctx context.Context, channel, tag, commit string) error {
	return modifySettings(ctx, func(s *settings) (bool, error) {
		seen := s.Highest[channel]
		order := semver.Compare(tag, seen.Tag)
		if order < 0 || (order == 0 && seen.Commit != commit) {
			return false, errors.New("release is older than or conflicts with a previously verified update")
		}
		if order == 0 {
			return false, nil
		}
		s.Highest[channel] = savedRelease{Tag: tag, Commit: commit}
		return true, nil
	})
}

func checkReplay(ctx context.Context, channel, current string) error {
	return modifySettings(ctx, func(s *settings) (bool, error) {
		if semver.Compare(s.Highest[channel].Tag, current) > 0 {
			return false, errors.New("previously verified update is missing from the release feed")
		}
		return false, nil
	})
}

func settingsDirectory() (string, error) {
	dir := "/var/lib/github-runner-manager/updates"
	if runtime.GOOS != "linux" || os.Geteuid() != 0 {
		base, err := os.UserConfigDir()
		if err != nil {
			return "", err
		}
		if runtime.GOOS == "windows" && filepath.IsAbs(os.Getenv("LOCALAPPDATA")) {
			base = os.Getenv("LOCALAPPDATA")
		}
		dir = filepath.Join(base, "GitHubRunnerManager", "updates")
	}
	if err := os.MkdirAll(dir, 0700); err != nil {
		return "", err
	}
	info, err := os.Lstat(dir)
	if err != nil {
		return "", err
	}
	if !info.IsDir() || runtime.GOOS != "windows" && info.Mode().Perm()&0077 != 0 {
		return "", errors.New("updates require a private settings directory")
	}
	return dir, nil
}

func modifySettings(ctx context.Context, modify func(*settings) (bool, error)) error {
	dir, err := settingsDirectory()
	if err != nil {
		return err
	}
	lock := flock.New(filepath.Join(dir, "preferences.lock"))
	wait, cancel := context.WithTimeout(ctx, 5*time.Second)
	defer cancel()
	locked, err := lock.TryLockContext(wait, 25*time.Millisecond)
	if err != nil {
		return err
	}
	if !locked {
		return errors.New("update preferences are locked")
	}
	defer lock.Close()
	path := filepath.Join(dir, "preferences.json")
	s := settings{Highest: map[string]savedRelease{}}
	data, err := os.ReadFile(path)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if err == nil {
		if err := json.Unmarshal(data, &s); err != nil {
			return err
		}
		if s.Highest == nil {
			s.Highest = make(map[string]savedRelease)
		}
	}
	changed, err := modify(&s)
	if err != nil || !changed {
		return err
	}
	file, err := os.CreateTemp(dir, ".preferences-*")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	err = json.NewEncoder(file).Encode(s)
	err = errors.Join(err, file.Close())
	if err != nil {
		return err
	}
	return os.Rename(file.Name(), path)
}
