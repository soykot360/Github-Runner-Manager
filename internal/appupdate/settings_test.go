package appupdate

import (
	"context"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/buildinfo"
)

func TestDefaultChannelFollowsTheInstalledVersion(t *testing.T) {
	dir := t.TempDir()
	for _, name := range []string{"HOME", "XDG_CONFIG_HOME", "LOCALAPPDATA", "AppData"} {
		t.Setenv(name, dir)
	}
	version := buildinfo.Version
	t.Cleanup(func() { buildinfo.Version = version })
	ctx := context.Background()
	expect := func(installed, channel string) {
		t.Helper()
		buildinfo.Version = installed
		if prefs, err := ReadPreferences(ctx); err != nil || prefs.Channel != channel {
			t.Fatalf("%s: channel %q (%v), want %q", installed, prefs.Channel, err, channel)
		}
	}
	expect("0.1.1-beta.6", "beta")
	// A check stores what it saw; that must not turn the default into a choice.
	if err := remember(ctx, "beta", "v0.1.1-beta.9", "commit"); err != nil {
		t.Fatal(err)
	}
	expect("0.1.1-beta.9", "beta")
	expect("1.0.0", "stable")
	expect("development", "stable")
	if err := SetPreferences(ctx, Preferences{Channel: "stable"}); err != nil {
		t.Fatal(err)
	}
	expect("0.1.1-beta.9", "stable")
}

func TestBetaChannelMovesToTheStableRelease(t *testing.T) {
	releases := []release{{Tag: "v0.1.1-beta.9", Immutable: true, Prerelease: true}, {Tag: "v1.0.0", Immutable: true}}
	for _, channel := range []string{"beta", "stable"} {
		if got := eligible(releases, "v0.1.1-beta.8", channel); len(got) == 0 || got[0].Tag != "v1.0.0" {
			t.Errorf("%s: %+v", channel, got)
		}
	}
}
