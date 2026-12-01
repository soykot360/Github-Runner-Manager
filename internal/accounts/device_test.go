package accounts

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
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
