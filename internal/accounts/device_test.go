package accounts

import (
	"context"
	"errors"
	"fmt"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/soykot360/Github-Runner-Manager/internal/githubapi"
	"github.com/soykot360/Github-Runner-Manager/internal/state"
)

func TestDeviceAuthorizationRejectsUnrelatedVerificationHost(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		_, _ = w.Write([]byte(`{"device_code":"test","user_code":"ABCD-EFGH","verification_uri":"https://other.example/login/device","interval":5,"expires_in":900}`))
	}))
	defer server.Close()
	config := deviceConfig{clientID: "testPublicID", base: server.URL, client: server.Client()}
	if _, err := config.start(context.Background(), false); !errors.Is(err, errInvalidDeviceResponse) {
		t.Fatalf("expected untrusted URL to be rejected, got %v", err)
	}
}

func TestDeviceAuthorizationUsesDocumentedEndpointsAndScopes(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodPost || r.Header.Get("Accept") != "application/json" || r.ParseForm() != nil {
			t.Error("invalid device request")
		}
		if r.FormValue("client_id") != "testPublicID" || r.FormValue("client_secret") != "" {
			t.Error("device authorization must use the configured public ID only")
		}
		switch r.URL.Path {
		case "/login/device/code":
			if r.FormValue("scope") != "read:org" {
				t.Error("initial authorization requested excessive access")
			}
			_, _ = w.Write([]byte(`{"device_code":"device-example","user_code":"ABCD-EFGH","verification_uri":"https://github.com/login/device","interval":1,"expires_in":30}`))
		case "/login/oauth/access_token":
			if r.FormValue("device_code") != "device-example" ||
				r.FormValue("grant_type") != "urn:ietf:params:oauth:grant-type:device_code" {
				t.Error("poll was not bound to the original device code")
			}
			_, _ = w.Write([]byte(`{"access_token":"example-access","token_type":"bearer"}`))
		default:
			t.Errorf("unexpected endpoint %s", r.URL.Path)
		}
	}))
	defer server.Close()
	config := deviceConfig{clientID: "testPublicID", base: server.URL, client: server.Client()}
	session, err := config.start(context.Background(), false)
	if err != nil || session.Prompt.UserCode != "ABCD-EFGH" {
		t.Fatalf("device flow did not start: %v", err)
	}
	token, err := session.Wait(context.Background())
	if err != nil || token != "example-access" {
		t.Fatalf("device flow could not complete: %v", err)
	}
}

// Every way a browser sign-in ends, against a fake GitHub: only completion
// saves an account, it is the account the token belongs to, and no other
// ending leaves a profile or a secret behind.
func TestDeviceSignInEndings(t *testing.T) {
	for name, c := range map[string]struct {
		replies []string // token endpoint answers, the last one repeated
		expires int
		cancel  bool
		slow    bool   // GitHub answers each poll after 1.5 s, so the code expires mid-request
		want    string // error text; empty means the account is saved
	}{
		"completed":         {replies: []string{`{"error":"authorization_pending"}`, `{"access_token":"device-token","token_type":"bearer"}`}, expires: 30},
		"declined":          {replies: []string{`{"error":"access_denied"}`}, expires: 30, want: "declined"},
		"code expired":      {replies: []string{`{"error":"expired_token"}`}, expires: 30, want: "expired"},
		"nobody entered it": {replies: []string{`{"error":"authorization_pending"}`}, expires: 2, want: "expired"},
		"expired mid-poll":  {replies: []string{`{"error":"authorization_pending"}`}, expires: 2, slow: true, want: "expired"},
		"cancelled":         {replies: []string{`{"error":"authorization_pending"}`}, expires: 30, cancel: true, want: "context canceled"},
		"token rejected":    {replies: []string{`{"access_token":"revoked-token","token_type":"bearer"}`}, expires: 30, want: "authentication failed"},
	} {
		t.Run(name, func(t *testing.T) {
			polls := 0
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if r.URL.Path == "/login/device/code" {
					_, _ = fmt.Fprintf(w, `{"device_code":"dc","user_code":"ABCD-EFGH","verification_uri":"https://github.com/login/device","interval":1,"expires_in":%d}`, c.expires)
					return
				}
				if c.slow {
					time.Sleep(1500 * time.Millisecond)
				}
				_, _ = w.Write([]byte(c.replies[min(polls, len(c.replies)-1)]))
				polls++
			}))
			defer server.Close()
			secrets := make(memoryVault)
			profiles, err := open(context.Background(), filepath.Join(t.TempDir(), "state"), secrets)
			if err != nil {
				t.Fatal(err)
			}
			defer profiles.Close()
			keys := len(secrets) // the database's own key
			profiles.verify = func(_ context.Context, _ string, token string) (githubapi.User, error) {
				if token != "device-token" {
					return githubapi.User{}, errors.New("authentication failed")
				}
				return githubapi.User{ID: 789, Login: "octo-device"}, nil
			}
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			session, err := deviceConfig{clientID: "testPublicID", base: server.URL, client: server.Client()}.start(ctx, false)
			if err != nil {
				t.Fatal(err)
			}
			if c.cancel {
				time.AfterFunc(1500*time.Millisecond, cancel) // the person presses Ctrl+C or closes the dialog
			}
			token, err := session.Wait(ctx)
			var account state.Account
			if err == nil {
				account, err = profiles.Add(ctx, token)
			}
			saved, listErr := profiles.List()
			switch {
			case listErr != nil:
				t.Fatal(listErr)
			case c.want == "" && (err != nil || account.Login != "octo-device" || account.GitHubID != 789 || secrets[account.ID] != "device-token" || len(saved) != 1 || len(secrets) != keys+1):
				t.Fatalf("completion: %+v %v, saved %v", account, err, saved)
			case c.want != "" && (err == nil || !strings.Contains(err.Error(), c.want)):
				t.Fatalf("want an error with %q, got %v", c.want, err)
			case c.want != "" && (len(saved) != 0 || len(secrets) != keys):
				t.Fatalf("a failed sign-in left %v and %d secrets", saved, len(secrets)-keys)
			}
		})
	}
}
