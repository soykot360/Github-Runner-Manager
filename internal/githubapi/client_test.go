package githubapi

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"strings"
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

func TestRunnerGroupsAndTokenRequests(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Header.Get("Authorization") != "Bearer fixture" {
			t.Error("request did not use selected account")
		}
		switch r.URL.Path {
		case "/orgs/example/actions/runner-groups":
			if r.Method != http.MethodGet || r.URL.Query().Get("per_page") != "100" {
				t.Errorf("unexpected group discovery request: %s %s", r.Method, r.URL)
			}
			_, _ = w.Write([]byte(`{"total_count":1,"runner_groups":[{"id":7,"name":"Restricted","visibility":"selected","default":false,"allows_public_repositories":false}]}`))
		case "/repos/example/project/actions/runners/registration-token":
			if r.Method != http.MethodPost {
				t.Errorf("registration token requested with %s", r.Method)
			}
			w.WriteHeader(http.StatusCreated)
			_, _ = w.Write([]byte(`{"token":"short-lived-fixture","expires_at":"2099-12-01T14:00:00Z"}`))
		case "/repos/example/project/actions/runners/remove-token":
			w.WriteHeader(http.StatusForbidden)
			_, _ = w.Write([]byte(`{"message":"sensitive-response-fixture"}`))
		default:
			t.Errorf("unexpected path %s", r.URL)
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer server.Close()
	c, err := New("fixture")
	if err != nil {
		t.Fatal(err)
	}
	c.base = server.URL
	groups, err := c.RunnerGroups(t.Context(), "org", "example")
	if err != nil || len(groups) != 1 || groups[0].ID != 7 || groups[0].Name != "Restricted" || groups[0].Visibility != "selected" {
		t.Fatalf("group discovery = %+v, %v", groups, err)
	}

	token, err := c.RegistrationToken(t.Context(), "repo", "example/project")
	if err != nil || token.Value() != "short-lived-fixture" {
		t.Fatalf("registration token was not parsed: %v", err)
	}
	public, err := json.Marshal(token)
	if err != nil || strings.Contains(string(public), token.Value()) || strings.Contains(fmt.Sprint(token), token.Value()) || strings.Contains(fmt.Sprintf("%#v", token), token.Value()) {
		t.Fatalf("token leaked during formatting")
	}
	_, err = c.RemovalToken(t.Context(), "repo", "example/project")
	if err == nil || strings.Contains(err.Error(), "sensitive-response-fixture") {
		t.Fatalf("expected a redacted permission error")
	}
}

func TestEnterpriseInventoryPath(t *testing.T) {
	path, err := RunnerEndpoint("enterprise", "example-group")
	if err != nil || path != "/enterprises/example-group/actions/runners" {
		t.Fatalf("enterprise path = %q, %v", path, err)
	}
}
