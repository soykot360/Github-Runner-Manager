//go:build linux

package appupdate

import "testing"

func TestUbuntuReleasesPickTheirOwnPackages(t *testing.T) {
	saved := ubuntuRelease
	t.Cleanup(func() { ubuntuRelease = saved })
	for _, test := range []struct{ release, file, platform string }{
		{"26.04", "ghrunner-cli_0.1.0_amd64.deb", "linux_amd64"},
		{"24.04", "ghrunner-cli_0.1.0_ubuntu2404_amd64.deb", "ubuntu2404_amd64"},
	} {
		ubuntuRelease = func() string { return test.release }
		if got := packageFor("linux", "amd64", "cli", "0.1.0"); got != test.file {
			t.Errorf("Ubuntu %s: packageFor = %q, want %q", test.release, got, test.file)
		}
		if got := platformKey("linux", "amd64"); got != test.platform {
			t.Errorf("Ubuntu %s: platformKey = %q, want %q", test.release, got, test.platform)
		}
		if got := packageTag(test.file, "linux", "amd64", "cli"); got != "v0.1.0" {
			t.Errorf("Ubuntu %s: packageTag(%q) = %q", test.release, test.file, got)
		}
		if !compatibleHost(t.Context()) {
			t.Errorf("Ubuntu %s should be supported", test.release)
		}
	}
	// Another release's package is never taken for this one.
	ubuntuRelease = func() string { return "24.04" }
	if got := packageTag("ghrunner-cli_0.1.0_amd64.deb", "linux", "amd64", "cli"); got != "" {
		t.Errorf("Ubuntu 24.04 accepted the 26.04 package: %q", got)
	}
	for _, release := range []string{"22.04", ""} {
		ubuntuRelease = func() string { return release }
		if compatibleHost(t.Context()) {
			t.Errorf("release %q should be unsupported", release)
		}
	}
}
