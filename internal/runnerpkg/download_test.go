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
	"time"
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

func TestDownloadRetriesTransientFailures(t *testing.T) {
	defer func(d time.Duration) { downloadRetryDelay = d }(downloadRetryDelay)
	downloadRetryDelay = time.Millisecond
	const payload = "synthetic release bytes"
	asset := Asset{Name: "test.tar.gz", SHA256: sha256.Sum256([]byte(payload)), Size: int64(len(payload))}
	ok := func() (*http.Response, error) {
		return &http.Response{StatusCode: 200, Body: io.NopCloser(strings.NewReader(payload)), ContentLength: -1}, nil
	}
	for _, tc := range []struct {
		name   string
		answer []func() (*http.Response, error)
		calls  int
		fail   string
	}{
		{name: "dropped connection", calls: 2, answer: []func() (*http.Response, error){
			func() (*http.Response, error) { return nil, errors.New("connection reset by peer") }, ok}},
		{name: "server errors", calls: 3, fail: "HTTP 502", answer: []func() (*http.Response, error){
			func() (*http.Response, error) { return &http.Response{StatusCode: 502, Body: http.NoBody}, nil }}},
		{name: "off-site redirect", calls: 1, fail: "outside the allowed", answer: []func() (*http.Response, error){
			func() (*http.Response, error) {
				return &http.Response{StatusCode: 302, Header: http.Header{"Location": {"https://untrusted.example/x?sig=secret"}}, Body: http.NoBody}, nil
			}}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			calls := 0
			do := roundTrip(func(r *http.Request) (*http.Response, error) {
				calls++
				return tc.answer[min(calls, len(tc.answer))-1]()
			})
			_, err := download(context.Background(), t.TempDir(), asset, do)
			if calls != tc.calls || (err == nil) != (tc.fail == "") || (err != nil && !strings.Contains(err.Error(), tc.fail)) {
				t.Fatalf("calls %d, err %v", calls, err)
			}
			if err != nil && (strings.Contains(err.Error(), "https://") || strings.Contains(err.Error(), "sig=")) {
				t.Fatalf("the error shows a URL: %v", err)
			}
		})
	}
}
