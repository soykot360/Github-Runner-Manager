package appupdate

import (
	"bytes"
	"context"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"strings"

	"github.com/sigstore/sigstore-go/pkg/bundle"
	"github.com/sigstore/sigstore-go/pkg/fulcio/certificate"
	"github.com/sigstore/sigstore-go/pkg/root"
	"github.com/sigstore/sigstore-go/pkg/tuf"
	"github.com/sigstore/sigstore-go/pkg/verify"
)

const issuer = "https://token.actions.githubusercontent.com"
const provenance = "https://slsa.dev/provenance/v1"

func authenticate(ctx context.Context, client *http.Client, item release, name, platform string) (Artifact, string, error) {
	var commit string
	var err error
	if item.publicWeb {
		commit, err = publicTaggedCommit(ctx, client, item.Tag)
	} else {
		commit, err = taggedCommit(ctx, client, item.Tag)
	}
	if err != nil {
		return Artifact{}, "", err
	}
	trusted, err := root.FetchTrustedRootWithOptions(tuf.DefaultOptions().WithContext(ctx).WithDisableLocalCache())
	if err != nil {
		return Artifact{}, "", fmt.Errorf("refresh Sigstore trust: %w", err)
	}
	verifier, err := verify.NewVerifier(trusted, verify.WithTransparencyLog(1),
		verify.WithObserverTimestamps(1), verify.WithSignedCertificateTimestamps(1))
	if err != nil {
		return Artifact{}, "", err
	}
	payload, err := checkedMetadata(ctx, client, item, "release-manifest.json")
	if err != nil {
		return Artifact{}, "", err
	}
	for _, proof := range []struct{ name, predicate string }{
		{"manifest.cosign.bundle.json", ""},
		{"release-signatures.sigstore.json", provenance},
	} {
		signed, err := checkedMetadata(ctx, client, item, proof.name)
		if err != nil {
			return Artifact{}, "", err
		}
		if err := verifyBundle(verifier, signed, "release.yml", commit, proof.predicate, verify.WithArtifact(bytes.NewReader(payload))); err != nil {
			return Artifact{}, "", fmt.Errorf("release manifest verification failed: %w", err)
		}
	}
	artifact, err := manifestPackage(payload, item, commit, name, platform)
	if err != nil {
		return Artifact{}, "", err
	}
	signed, err := checkedMetadata(ctx, client, item, "build-provenance.sigstore.json")
	if err != nil {
		return Artifact{}, "", err
	}
	digest, _ := hex.DecodeString(artifact.SHA256)
	if err := verifyBundle(verifier, signed, "ci.yml", commit, provenance, verify.WithArtifactDigest("sha256", digest)); err != nil {
		return Artifact{}, "", fmt.Errorf("package build provenance verification failed: %w", err)
	}
	return artifact, commit, nil
}

type gitObject struct {
	Type string `json:"type"`
	SHA  string `json:"sha"`
}

func taggedCommit(ctx context.Context, client *http.Client, tag string) (string, error) {
	var ref struct {
		Ref    string    `json:"ref"`
		Object gitObject `json:"object"`
	}
	if err := apiJSON(ctx, client, "/git/ref/tags/"+tag, &ref); err != nil {
		return "", err
	}
	if ref.Ref != "refs/tags/"+tag || ref.Object.Type != "tag" || !commitPattern.MatchString(ref.Object.SHA) {
		return "", errors.New("release has no matching annotated tag")
	}
	var object struct {
		Tag    string    `json:"tag"`
		Object gitObject `json:"object"`
	}
	if err := apiJSON(ctx, client, "/git/tags/"+ref.Object.SHA, &object); err != nil {
		return "", err
	}
	if object.Tag != tag || object.Object.Type != "commit" || !commitPattern.MatchString(object.Object.SHA) {
		return "", errors.New("release tag does not point to a commit")
	}
	return object.Object.SHA, nil
}

func manifestPackage(payload []byte, item release, commit, name, platform string) (Artifact, error) {
	var m manifest
	if err := json.Unmarshal(payload, &m); err != nil {
		return Artifact{}, err
	}
	channel := "stable"
	if item.Prerelease {
		channel = "preview"
	}
	if m.Schema != 1 || m.Repository != Repository || m.SourceRef != sourceRef ||
		m.SourceCommit != commit || m.Tag != item.Tag || m.Version != strings.TrimPrefix(item.Tag, "v") ||
		m.Channel != channel {
		return Artifact{}, errors.New("signed manifest does not match the release tag")
	}
	matches := 0
	var asset Artifact
	for _, entry := range m.Assets {
		if entry.Name == name {
			asset = entry
			matches++
		}
	}
	if matches != 1 || asset.Platform != platform || asset.Size <= 0 || asset.Size > packageLimit || !sha256Pattern.MatchString(asset.SHA256) {
		return Artifact{}, errors.New("signed manifest does not uniquely identify a valid compatible package")
	}
	remote, err := publishedAsset(item, name)
	if err != nil {
		return Artifact{}, err
	}
	if (!item.publicWeb && remote.Size != asset.Size) || remote.Digest != "sha256:"+asset.SHA256 {
		return Artifact{}, errors.New("public release asset metadata differs from the signed manifest")
	}
	return asset, nil
}

func verifyBundle(verifier *verify.Verifier, data []byte, workflow, commit, predicate string, artifact verify.ArtifactPolicyOption) error {
	identityURI := repositoryURL + "/.github/workflows/" + workflow + "@" + sourceRef
	san, err := verify.NewSANMatcher(identityURI, "")
	if err != nil {
		return err
	}
	ca, err := verify.NewIssuerMatcher(issuer, "")
	if err != nil {
		return err
	}
	identity, err := verify.NewCertificateIdentity(san, ca, certificate.Extensions{
		SourceRepositoryURI: repositoryURL, SourceRepositoryRef: sourceRef, SourceRepositoryDigest: commit,
		BuildSignerDigest: commit, RunnerEnvironment: "github-hosted",
	})
	if err != nil {
		return err
	}
	var b bundle.Bundle
	if err := json.Unmarshal(data, &b); err != nil {
		return err
	}
	result, err := verifier.Verify(&b, verify.NewPolicy(artifact, verify.WithCertificateIdentity(identity)))
	if err != nil {
		return err
	}
	if result.Statement.GetPredicateType() != predicate {
		return errors.New("unexpected Sigstore signature or provenance type")
	}
	return nil
}
