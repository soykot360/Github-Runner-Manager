package githubapi

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestAccessProbesAreReadOnlyAndDoNotAssumeWrite(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet {
			t.Errorf("unexpected method %s", r.Method)
		}
		switch r.URL.Path {
		case "/user":
			w.Header().Set("GitHub-Authentication-Token-Expiration", "2027-01-01 00:00:00 UTC")
			fmt.Fprint(w, `{"id":1,"login":"tester"}`)
		case "/repos/acme/project":
			fmt.Fprint(w, `{"id":2}`)
		case "/repos/acme/project/actions/runners":
			w.Header().Set("X-Accepted-GitHub-Permissions", "administration=read")
			w.WriteHeader(http.StatusOK)
		default:
			t.Errorf("unexpected probe %s", r.URL.Path)
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer server.Close()
	client := &Client{base: server.URL, token: "test-token", http: server.Client()}
	report, err := client.ValidateAccess(context.Background(), "repo", "acme", "project")
	if err != nil || report.User.Login != "tester" || report.ExpiresAt == "" {
		t.Fatalf("identity and expiry unavailable: %+v, %v", report, err)
	}
	if len(report.Capabilities) != 5 || report.Capabilities[2].Status != "available" ||
		report.Capabilities[2].Required != "administration=read" || report.Capabilities[3].Status != "unverified" {
		t.Fatalf("unexpected capability report: %+v", report.Capabilities)
	}
}

func TestClassifyGitHubAccess(t *testing.T) {
	for _, tc := range []struct {
		status int
		header http.Header
		body   string
		want   string
	}{
		{401, nil, "", "invalid_credential"},
		{403, http.Header{"X-Github-Sso": {"required; url=https://example.invalid"}}, "", "sso_required"},
		{403, http.Header{"X-Ratelimit-Remaining": {"0"}}, "", "rate_limited"},
		{403, nil, `{"message":"The token is awaiting organization approval"}`, "organization_approval_required"},
		{404, nil, "", "missing_or_hidden"},
	} {
		if got := accessStatus(tc.status, tc.header, []byte(tc.body)); got != tc.want {
			t.Errorf("status %d got %q want %q", tc.status, got, tc.want)
		}
	}
}

func TestIdentityReportsLimitedDiscoveryWithoutRejectingConnection(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/user":
			fmt.Fprint(w, `{"id":1,"login":"tester"}`)
		case "/user/repos":
			fmt.Fprint(w, "[]")
		case "/user/orgs":
			w.WriteHeader(http.StatusForbidden)
		default:
			t.Errorf("unexpected probe %s", r.URL.Path)
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer server.Close()
	client := &Client{base: server.URL, token: "test-token", http: server.Client()}
	report, err := client.ValidateAccess(context.Background(), "identity", "", "")
	if err != nil || len(report.Capabilities) < 3 || report.Capabilities[1].Status != "available" ||
		report.Capabilities[2].Status != "missing_permission" {
		t.Fatalf("limited discovery did not produce the expected report: %+v, %v", report, err)
	}
}
