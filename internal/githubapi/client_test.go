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

// Enterprise scopes and Enterprise hosts are gone: neither builds a request,
// and a saved Enterprise host is refused rather than sent to github.com.
func TestEnterpriseRemoved(t *testing.T) {
	if path, err := RunnerEndpoint("enterprise", "example-group"); err == nil {
		t.Fatalf("enterprise path = %q", path)
	}
	if _, err := groupsFor(t, "enterprise"); err == nil {
		t.Fatal("enterprise runner groups accepted")
	}
	for _, host := range []string{"ghe.example.com", "octo.ghe.com"} {
		if c, err := NewForHost("token", host); err == nil || c != nil || !strings.Contains(err.Error(), "never contacts") || !LegacyHost(host) {
			t.Fatalf("NewForHost(%s) = %v, %v", host, c, err)
		}
	}
	for _, host := range []string{"", "github.com"} {
		if c, err := NewForHost("token", host); err != nil || c.base != "https://api.github.com" {
			t.Fatalf("NewForHost(%q) = %v", host, err)
		}
	}
	if LegacyHost("github.com") || LegacyHost("bad_host") {
		t.Fatal("LegacyHost accepts github.com or a malformed name")
	}
}

func groupsFor(t *testing.T, scope string) ([]RunnerGroup, error) {
	c, err := New("token")
	if err != nil {
		t.Fatal(err)
	}
	return c.RunnerGroups(t.Context(), scope, "example-group")
}

func TestInspectRunner(t *testing.T) {
	var requests atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		requests.Add(1)
		if r.Method != http.MethodGet || r.Header.Get("Authorization") != "Bearer fixture" {
			t.Errorf("unexpected runner inspection request: %s %s", r.Method, r.URL)
		}
		switch r.URL.Path {
		case "/orgs/example/actions/runners/42":
			fmt.Fprint(w, `{"id":42,"name":"build-east","os":"linux","status":"online","busy":true,"labels":[{"id":1,"name":"X64","type":"read-only"},{"id":17,"name":"gpu","type":"custom"}]}`)
		case "/orgs/example/actions/runners/43":
			fmt.Fprint(w, `{"id":42,"name":"wrong-runner","status":"online"}`)
		default:
			t.Errorf("unexpected endpoint: %s", r.URL)
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer server.Close()

	client, err := New("fixture")
	if err != nil {
		t.Fatal(err)
	}
	client.base = server.URL
	ctx := context.Background()
	for _, id := range []string{"0", "-1", "+42", "2/42", "9223372036854775808"} {
		if _, err := client.InspectRunner(ctx, "org", "example", id); err == nil {
			t.Errorf("accepted invalid ID %q", id)
		}
	}
	if requests.Load() != 0 {
		t.Fatal("an invalid runner ID reached GitHub")
	}
	details, err := client.InspectRunner(ctx, "org", "example", "42")
	if err != nil || details.ID != 42 || !details.Busy || details.Status != "online" || len(details.Labels) != 2 || details.Labels[1].Type != "custom" {
		t.Fatalf("unexpected runner: %+v, error %v", details, err)
	}
	if _, err := client.InspectRunner(ctx, "org", "example", "43"); err == nil {
		t.Fatal("accepted mismatched runner")
	}
}

func TestRunnerTokenRetriesGitHubServerErrors(t *testing.T) {
	old := tokenRetryDelay
	tokenRetryDelay = 0
	defer func() { tokenRetryDelay = old }()
	for _, tc := range []struct {
		statuses []int
		calls    int32
		ok       bool
	}{
		{[]int{502, 500, 201}, 3, true},
		{[]int{500, 500, 500, 201}, 3, false},
		{[]int{403, 201}, 1, false}, // a refusal is not retried
	} {
		var calls atomic.Int32
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
			status := tc.statuses[calls.Add(1)-1]
			w.WriteHeader(status)
			if status == http.StatusCreated {
				_, _ = w.Write([]byte(`{"token":"short-lived-fixture","expires_at":"2099-12-01T14:00:00Z"}`))
			}
		}))
		c, err := New("test-only")
		if err != nil {
			t.Fatal(err)
		}
		c.base = server.URL
		_, err = c.RemovalToken(context.Background(), "repo", "example/project")
		server.Close()
		if (err == nil) != tc.ok || calls.Load() != tc.calls {
			t.Errorf("%v: err %v after %d calls, want ok=%v after %d", tc.statuses, err, calls.Load(), tc.ok, tc.calls)
		}
	}
}
