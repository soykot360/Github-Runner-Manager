package runnerpkg

import (
	"context"
	"crypto/sha256"
	"errors"
	"io"
	"net/http"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

type roundTrip func(*http.Request) (*http.Response, error)

func (f roundTrip) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

func TestVerifiedDownload(t *testing.T) {
	const payload = "synthetic release bytes"
	for _, tc := range []struct {
		name, body string
		redirect   string
		expect     bool
	}{
		{name: "exact asset", body: payload, expect: true},
		{name: "official CDN redirect", body: payload, redirect: "https://release-assets.githubusercontent.com/example", expect: true},
		{name: "corrupt digest", body: "replaced release bytes"},
		{name: "truncated transfer", body: "short"},
		{name: "excess length", body: payload + "extra"},
		{name: "off-site redirect", body: payload, redirect: "https://untrusted.example/runner"},
		{name: "downgrade redirect", body: payload, redirect: "http://release-assets.githubusercontent.com/runner"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			parent := t.TempDir()
			asset := Asset{Name: "test.tar.gz", SHA256: sha256.Sum256([]byte(payload)), Size: int64(len(payload))}
			do := roundTrip(func(r *http.Request) (*http.Response, error) {
				want, _ := url.Parse("https://github.com/actions/runner/releases/download/v" + Version + "/test.tar.gz")
				if r.URL.String() == want.String() {
					if tc.redirect != "" {
						return &http.Response{StatusCode: 302, Header: http.Header{"Location": {tc.redirect}}, Body: http.NoBody}, nil
					}
				} else if r.URL.Host != "release-assets.githubusercontent.com" {
					t.Errorf("request left allowed origin: %s", r.URL.Host)
					return nil, errors.New("unexpected host")
				}
				if r.Header.Get("Authorization") != "" {
					t.Error("release request included credentials")
				}
				return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(tc.body)), ContentLength: -1}, nil
			})
			path, err := download(context.Background(), parent, asset, do)
			if (err == nil) != tc.expect {
				t.Fatalf("unexpected download result: %v", err)
			}
			if tc.expect {
				got, err := os.ReadFile(path)
				if err != nil || string(got) != payload || filepath.Base(path) != asset.Name {
					t.Fatalf("downloaded file incorrect: %v", err)
				}
			} else if entries, err := os.ReadDir(parent); err != nil || len(entries) != 0 {
				t.Fatalf("failed download left files: %v, %v", entries, err)
			}
		})
	}
}
