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
