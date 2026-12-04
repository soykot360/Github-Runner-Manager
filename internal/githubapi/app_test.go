package githubapi

import (
	"context"
	"crypto"
	"crypto/rand"
	"crypto/rsa"
	"crypto/sha256"
	"crypto/x509"
	"encoding/base64"
	"encoding/json"
	"encoding/pem"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func testKey(t *testing.T) *rsa.PrivateKey {
	t.Helper()
	key, err := rsa.GenerateKey(rand.Reader, 2048)
	if err != nil {
		t.Fatal(err)
	}
	return key
}

func TestAppJWTIsSignedAndShortLived(t *testing.T) {
	key := testKey(t)
	now := time.Unix(1_800_000_000, 0)
	token, err := App{ID: 42, Key: key}.jwt(now)
	if err != nil {
		t.Fatal(err)
	}
	parts := strings.Split(token, ".")
	if len(parts) != 3 {
		t.Fatalf("not a JWT: %q", token)
	}
	sig, _ := base64.RawURLEncoding.DecodeString(parts[2])
	digest := sha256.Sum256([]byte(parts[0] + "." + parts[1]))
	if err := rsa.VerifyPKCS1v15(&key.PublicKey, crypto.SHA256, digest[:], sig); err != nil {
		t.Fatalf("signature does not verify: %v", err)
	}
	raw, _ := base64.RawURLEncoding.DecodeString(parts[1])
	var claims struct {
		Iat, Exp int64
		Iss      string
	}
	if err := json.Unmarshal(raw, &claims); err != nil {
		t.Fatal(err)
	}
	if claims.Iss != "42" || claims.Exp-claims.Iat > 600 || claims.Iat > now.Unix() {
		t.Fatalf("claims %+v", claims)
	}
}

func TestParseAppKeyForms(t *testing.T) {
	key := testKey(t)
	pkcs1 := pem.EncodeToMemory(&pem.Block{Type: "RSA PRIVATE KEY", Bytes: x509.MarshalPKCS1PrivateKey(key)})
	der8, _ := x509.MarshalPKCS8PrivateKey(key)
	pkcs8 := pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: der8})
	for name, data := range map[string][]byte{"pkcs1": pkcs1, "pkcs8": pkcs8, "vault": []byte(EncodeAppKey(key))} {
		got, err := ParseAppKey(data)
		if err != nil || !got.Equal(key) {
			t.Fatalf("%s: %v", name, err)
		}
	}
	if _, err := ParseAppKey([]byte("ghp_notakey")); err == nil {
		t.Fatal("a token was accepted as a key")
	}
	small, _ := rsa.GenerateKey(rand.Reader, 1024)
	if _, err := ParseAppKey([]byte(EncodeAppKey(small))); err == nil {
		t.Fatal("a 1024-bit key was accepted")
	}
}

func TestInstallationTokenIsCachedAndUsed(t *testing.T) {
	var minted atomic.Int32
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		auth := r.Header.Get("Authorization")
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/app/installations/7/access_tokens":
			if strings.Count(auth, ".") != 2 {
				t.Errorf("token request not signed with the App JWT: %q", auth)
			}
			minted.Add(1)
			w.WriteHeader(http.StatusCreated)
			_ = json.NewEncoder(w).Encode(map[string]any{"token": "ghs_installation", "expires_at": time.Now().Add(time.Hour)})
		case r.URL.Path == "/repos/o/r/actions/runners":
			if auth != "Bearer ghs_installation" {
				t.Errorf("API call used %q", auth)
			}
			_, _ = w.Write([]byte(`{"total_count":0,"runners":[]}`))
		default:
			http.NotFound(w, r)
		}
	}))
	defer server.Close()
	c, err := App{ID: 1, Key: testKey(t), base: server.URL}.Installation(7, User{Login: "octo-org"}, "Organization")
	if err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 3; i++ {
		var out map[string]any
		if err := c.Get(context.Background(), "/repos/o/r/actions/runners", &out); err != nil {
			t.Fatal(err)
		}
	}
	if minted.Load() != 1 {
		t.Fatalf("installation token minted %d times, want 1", minted.Load())
	}
}
