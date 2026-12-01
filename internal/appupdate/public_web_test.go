package appupdate

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"strings"
	"testing"
)

type testTransport func(*http.Request) (*http.Response, error)

func (f testTransport) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestReleaseAPILimitIsDistinguishable(t *testing.T) {
	for _, status := range []int{http.StatusForbidden, http.StatusTooManyRequests} {
		c := &http.Client{Transport: testTransport(func(*http.Request) (*http.Response, error) {
			return &http.Response{StatusCode: status, Header: http.Header{"X-Ratelimit-Remaining": {"0"}},
				Body: io.NopCloser(strings.NewReader(""))}, nil
		})}
		_, err := get(context.Background(), c, "https://api.github.com/repos/"+Repository+"/releases")
		if !errors.Is(err, errRateLimited) {
			t.Fatalf("HTTP %d: expected typed rate limit, got %v", status, err)
		}
	}
}

func TestPublicReleaseRequiresAnnotatedTag(t *testing.T) {
	title := "refs/tags/v0.1.0-beta.2"
	const tag = "28d5a42190ddec4ee4b0cb08c808d0f6808afb4f"
	const commit = "a6c9db2c3628d1f9b9f0c188c1a3ab4302c15b34"
	for _, suffix := range []string{"", "0048" + commit + " " + title + "^{}\n"} {
		payload := "001e# service=git-upload-pack\n0000" + "0045" + tag + " " + title + "\n" + suffix + "0000"
		got, err := advertisedTagCommit([]byte(payload), "v0.1.0-beta.2")
		if suffix == "" && err == nil || suffix != "" && (got != commit || err != nil) {
			t.Fatalf("tag peel %q: got %q, %v", suffix, got, err)
		}
	}
}

func TestPublicBadgeRejectsImmutableLabelInEditableNotes(t *testing.T) {
	const tag = "v0.1.0-beta.2"
	legitimate := `<div><svg class="octicon octicon-lock"></svg><span>
Immutable <span class="sr-only">release. Only release title and notes can be modified.</span></span></div>`
	page := `<a href="` + repositoryPath + `/tree/` + tag + `">Tag</a>
<span class="Label--warning">Pre-release</span>%s
<include-fragment src="` + repositoryURL + `/releases/expanded_assets/` + tag + `"></include-fragment>`
	for _, test := range []struct {
		content string
		want    bool
	}{
		{legitimate, true},
		{`<div class="markdown-body">` + legitimate + `</div>`, false},
	} {
		got, prerelease, _, err := publicReleaseBadge([]byte(fmt.Sprintf(page, test.content)), tag)
		if got != test.want || !prerelease || err != nil {
			t.Fatalf("immutable=%t prerelease=%t error=%v", got, prerelease, err)
		}
	}
}

func TestPublicAssetEntryRequiresMatchingDigestName(t *testing.T) {
	const tag = "v0.1.0-beta.2"
	const name = "release-manifest.json"
	hash := "sha256:" + strings.Repeat("d", 64)
	prefix := repositoryPath + "/releases/download/" + tag + "/"
	entry := `<ul><li><a href="` + prefix + name + `">File</a>
<clipboard-copy aria-label="Copy to clipboard digest for %s" value="` + hash + `"></clipboard-copy></li></ul>`
	assets, err := publicReleaseAssets([]byte(fmt.Sprintf(entry, name)), tag)
	if err != nil || len(assets) != 1 || assets[0].Digest != hash {
		t.Fatalf("valid entry: %+v, %v", assets, err)
	}
	if _, err := publicReleaseAssets([]byte(fmt.Sprintf(entry, "wrong.json")), tag); err == nil {
		t.Fatal("accepted an asset labeled with another file's digest")
	}
}
