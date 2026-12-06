package runnerpkg

import (
	"context"
	"io"
	"net/http"
	"strings"
	"testing"
)

func TestReleaseReadsPublishedDigest(t *testing.T) {
	const sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
	body := `{"tag_name":"v2.340.0","body":"notes\n<!-- BEGIN SHA linux-x64 -->` + sha + `<!-- END SHA linux-x64 -->","assets":[{"name":"actions-runner-linux-x64-2.340.0.tar.gz","size":123}]}`
	rt := roundTrip(func(r *http.Request) (*http.Response, error) {
		if r.URL.String() != releaseAPI+"/tags/v2.340.0" {
			t.Errorf("unexpected request %s", r.URL)
		}
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(body))}, nil
	})
	a, err := release2asset(context.Background(), rt, "2.340.0", "linux", "amd64")
	if err != nil {
		t.Fatal(err)
	}
	if a.Size != 123 || a.Version != "2.340.0" || a.SHA256[0] != 0xaa || a.Name != "actions-runner-linux-x64-2.340.0.tar.gz" {
		t.Fatalf("%+v", a)
	}
	if _, err := release2asset(context.Background(), rt, "2.340.0", "darwin", "arm64"); err == nil {
		t.Fatal("a platform without a published digest must be refused")
	}
	if _, err := release2asset(context.Background(), rt, "2.340.0; rm", "linux", "amd64"); err == nil {
		t.Fatal("malformed versions must be refused")
	}
}

func TestReleaseNamesGitHubsRateLimit(t *testing.T) {
	rt := roundTrip(func(r *http.Request) (*http.Response, error) {
		h := http.Header{}
		h.Set("X-RateLimit-Remaining", "0")
		h.Set("X-RateLimit-Reset", "1796560440") // 2026-12-06 12:34 UTC
		return &http.Response{StatusCode: http.StatusForbidden, Header: h, Body: io.NopCloser(strings.NewReader(`{}`))}, nil
	})
	_, err := release2asset(context.Background(), rt, "2.340.0", "linux", "amd64")
	if err == nil || !strings.Contains(err.Error(), "used up until 12:34 UTC") || !strings.Contains(err.Error(), "nothing was changed") {
		t.Fatalf("got %v", err)
	}
	other := roundTrip(func(r *http.Request) (*http.Response, error) {
		return &http.Response{StatusCode: http.StatusForbidden, Header: http.Header{}, Body: io.NopCloser(strings.NewReader(`{}`))}, nil
	})
	if _, err := release2asset(context.Background(), other, "2.340.0", "linux", "amd64"); err == nil || !strings.Contains(err.Error(), "HTTP 403") {
		t.Fatalf("a refusal that is not the rate limit keeps its status: %v", err)
	}
}
