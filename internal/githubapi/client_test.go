package githubapi

import (
	"context"
	"net/http"
	"net/http/httptest"
	"sync/atomic"
	"testing"
)

func TestRunnerEndpoint(t *testing.T) {
	for _, tc := range []struct {
		scope, target, want string
	}{
		{"repo", "owner/project", "/repos/owner/project/actions/runners"},
		{"org", "company", "/orgs/company/actions/runners"},
		{"repo", "owner/../project", ""},
		{"org", "../evil", ""},
		{"repo", "owner/project?x=y", ""},
	} {
		got, err := RunnerEndpoint(tc.scope, tc.target)
		if got != tc.want || (err != nil) != (tc.want == "") {
			t.Errorf("%s %s: got %q, error %v", tc.scope, tc.target, got, err)
		}
	}
}

func TestGetAndRejectRedirect(t *testing.T) {
	var redirected atomic.Bool
	other := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		redirected.Store(true)
		w.WriteHeader(http.StatusOK)
	}))
	defer other.Close()
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer test-only" {
			t.Error("missing authentication")
		}
		if r.URL.Path == "/redirect" {
			http.Redirect(w, r, other.URL, http.StatusFound)
			return
		}
		_, _ = w.Write([]byte(`{"login":"example","id":7}`))
	}))
	defer server.Close()
	c, err := New("test-only")
	if err != nil {
		t.Fatal(err)
	}
	c.base = server.URL
	var user User
	if err := c.Get(context.Background(), "/user", &user); err != nil || user.Login != "example" {
		t.Fatalf("unexpected user: %+v, %v", user, err)
	}
	if err := c.Get(context.Background(), "/redirect", &user); err == nil || redirected.Load() {
		t.Fatal("redirect was accepted")
	}
	if err := c.Get(context.Background(), "//evil.example", &user); err == nil {
		t.Fatal("absolute destination was accepted")
	}
}
