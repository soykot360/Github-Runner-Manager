package appupdate

import (
	"bytes"
	"context"
	"crypto/sha256"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/sigstore/sigstore-go/pkg/root"
	"github.com/sigstore/sigstore-go/pkg/tuf"
	"github.com/sigstore/sigstore-go/pkg/verify"
)

func TestPublishedReleaseProofs(t *testing.T) {
	// Optional integration test using the public assets from alpha.1.
	dir := os.Getenv("GHRUNNER_RELEASE_FIXTURE")
	if dir == "" {
		t.Skip("Set GHRUNNER_RELEASE_FIXTURE to a directory of published alpha release artifacts")
	}
	load := func(name string) []byte {
		t.Helper()
		content, err := os.ReadFile(filepath.Join(dir, name))
		if err != nil {
			t.Fatal(err)
		}
		return content
	}
	ctx, cancel := context.WithTimeout(t.Context(), time.Minute)
	defer cancel()
	trust, err := root.FetchTrustedRootWithOptions(tuf.DefaultOptions().WithContext(ctx).WithDisableLocalCache())
	if err != nil {
		t.Fatal(err)
	}
	v, err := verify.NewVerifier(trust, verify.WithTransparencyLog(1), verify.WithObserverTimestamps(1), verify.WithSignedCertificateTimestamps(1))
	if err != nil {
		t.Fatal(err)
	}
	const source = "95a42ae89d32b65254bddc281194c0447802cece"
	manifest := load("release-manifest.json")
	for _, proof := range []struct{ file, predicate string }{
		{"manifest.cosign.bundle.json", ""},
		{"release-signatures.sigstore.json", provenance},
	} {
		signed := load(proof.file)
		if err := verifyBundle(v, signed, "release.yml", source, proof.predicate, verify.WithArtifact(bytes.NewReader(manifest))); err != nil {
			t.Fatalf("%s: %v", proof.file, err)
		}
		if err := verifyBundle(v, signed, "release.yml", strings.Repeat("0", 40), proof.predicate, verify.WithArtifact(bytes.NewReader(manifest))); err == nil {
			t.Fatal("proof accepted a false source revision")
		}
	}
	artifact := sha256.Sum256(load("ghrunner-desktop_0.1.0-alpha.1_macos_arm64.dmg"))
	if err := verifyBundle(v, load("build-provenance.sigstore.json"), "ci.yml", source, provenance, verify.WithArtifactDigest("sha256", artifact[:])); err != nil {
		t.Fatal(err)
	}
}
