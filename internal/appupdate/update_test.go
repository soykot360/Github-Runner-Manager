package appupdate

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"strings"
	"testing"
)

func TestCandidateFilters(t *testing.T) {
	releases := []release{
		{Tag: "v1.0.0", Immutable: true, Draft: true},
		{Tag: "v0.2.0", Immutable: true},
		{Tag: "v0.2.1-beta.2", Immutable: true, Prerelease: true},
		{Tag: "v0.2.1-beta.10", Immutable: true, Prerelease: true},
		{Tag: "v0.3.0", Immutable: false},
		{Tag: "v0.4.0-dev.99", Immutable: true, Prerelease: true},
	}
	for channel, want := range map[string]string{"stable": "v0.2.0", "beta": "v0.2.1-beta.10"} {
		items := eligible(releases, "v0.1.0-alpha.1", channel)
		if len(items) == 0 || items[0].Tag != want {
			t.Fatalf("%s selected %+v; want %s", channel, items, want)
		}
	}
	if len(eligible(releases, "v0.2.1-beta.10", "beta")) != 0 {
		t.Fatal("equal or older versions cannot be offered")
	}
}

func TestAssetDigestCoversExactLength(t *testing.T) {
	sum := sha256.Sum256([]byte("release-bytes"))
	digest := hex.EncodeToString(sum[:])
	if err := verifyPayload(strings.NewReader("release-bytes"), int64(len("release-bytes")), digest); err != nil {
		t.Fatal(err)
	}
	for _, input := range []string{"short", "substitution", "release-bytes-extra"} {
		if err := verifyPayload(strings.NewReader(input), int64(len("release-bytes")),
			digest); err == nil {
			t.Fatalf("accepted %q", input)
		}
	}
}

func TestPackageNames(t *testing.T) {
	if got := packageFor("darwin", "arm64", "desktop", "0.1.0-alpha.2"); got != "ghrunner-desktop_0.1.0-alpha.2_macos_arm64.dmg" {
		t.Fatal(got)
	}
	if got := packageFor("windows", "arm64", "desktop", "0.1.0-alpha.2"); got != "ghrunner-desktop_0.1.0-alpha.2_windows_arm64.exe" {
		t.Fatal(got)
	}
	if got := packageFor("linux", "arm", "cli", "0.1.0-alpha.2"); got != "" {
		t.Fatal(got)
	}
}

func TestPackageTagMatchesProductAndPlatform(t *testing.T) {
	for _, test := range []struct{ file, tag string }{
		{"ghrunner-cli_0.1.0-alpha.1_macos_arm64.tar.gz", "v0.1.0-alpha.1"},
		{"ghrunner-cli_0.1.0_macos_arm64.tar.gz", "v0.1.0"},
		{"ghrunner-desktop_0.1.0_macos_arm64.dmg", ""},
		{"ghrunner-cli_0.1.0_macos_amd64.tar.gz", ""},
		{"ghrunner-cli_00.1.0_macos_arm64.tar.gz", ""},
		{"ghrunner-cli_0.1.0_macos_arm64.tar.gz.exe", ""},
	} {
		if got := packageTag(test.file, "darwin", "arm64", "cli"); got != test.tag {
			t.Errorf("packageTag(%q) = %q, want %q", test.file, got, test.tag)
		}
	}
}

func TestManifestBindsSourcePlatformAndArtifact(t *testing.T) {
	tag := "v0.1.0-alpha.2"
	name := packageFor("darwin", "arm64", "desktop", "0.1.0-alpha.2")
	commit := strings.Repeat("a", 40)
	digest := strings.Repeat("b", 64)
	record := manifest{Schema: 1, Repository: Repository, SourceRef: sourceRef, SourceCommit: commit,
		Tag: tag, Version: "0.1.0-alpha.2", Channel: "preview",
		Assets: []Artifact{{Name: name, Platform: "macos_arm64", Size: 10, SHA256: digest}}}
	item := release{Tag: tag, Prerelease: true, Immutable: true,
		Assets: []remoteAsset{{Name: name, Size: 10, Digest: "sha256:" + digest, URL: releaseURL(tag, name)}}}
	body, err := json.Marshal(record)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := manifestPackage(body, item, commit, name, "macos_arm64"); err != nil {
		t.Fatal(err)
	}
	if _, err := manifestPackage(body, item, strings.Repeat("c", 40), name, "macos_arm64"); err == nil {
		t.Fatal("substituted source was accepted")
	}
	if _, err := manifestPackage(body, item, commit, name, "macos_amd64"); err == nil {
		t.Fatal("wrong platform was accepted")
	}
	item.Assets[0].Size++
	if _, err := manifestPackage(body, item, commit, name, "macos_arm64"); err == nil {
		t.Fatal("substituted asset metadata was accepted")
	}
}

func TestUbuntuPackage(t *testing.T) {
	for in, want := range map[[3]string][2]string{
		{"cli", "26.04", "amd64"}:     {"ghrunner-cli_1.2.3_amd64.deb", "linux_amd64"},
		{"desktop", "24.04", "arm64"}: {"ghrunner-desktop_1.2.3_ubuntu2404_arm64.deb", "ubuntu2404_arm64"},
		{"cli", "22.04", "amd64"}:     {}, {"portable", "26.04", "amd64"}: {}, {"cli", "26.04", "riscv64"}: {},
	} {
		if name, platform := ubuntuPackage("1.2.3", in[0], in[1], in[2]); name != want[0] || platform != want[1] {
			t.Errorf("%v: %s %s, want %v", in, name, platform, want)
		}
	}
}
