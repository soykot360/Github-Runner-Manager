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
	"errors"
	"fmt"
	"net/http"
	"strconv"
	"sync"
	"time"
)

// App is a GitHub App's identity: its ID and private key. Requests made with
// the key itself only reach /app endpoints; everything else uses short-lived
// installation tokens.
type App struct {
	ID   int64
	Key  *rsa.PrivateKey
	Host string
	base string // tests only: API root of a fake server
}

// AppInfo describes the App as GitHub reports it.
type AppInfo struct {
	ID   int64  `json:"id"`
	Slug string `json:"slug"`
	Name string `json:"name"`
}

// Installation is where an App is installed.
type Installation struct {
	ID      int64  `json:"id"`
	Account User   `json:"account"`
	Target  string `json:"target_type"`
	// RepositorySelection is "all" or "selected".
	RepositorySelection string `json:"repository_selection"`
}

// ParseAppKey reads a GitHub App private key in PEM (PKCS#1 or PKCS#8) or the
// base64 DER form the vault stores.
func ParseAppKey(data []byte) (*rsa.PrivateKey, error) {
	der := data
	if block, _ := pem.Decode(data); block != nil {
		der = block.Bytes
	} else if raw, err := base64.StdEncoding.DecodeString(string(data)); err == nil {
		der = raw
	}
	if key, err := x509.ParsePKCS1PrivateKey(der); err == nil {
		return key, validAppKey(key)
	}
	parsed, err := x509.ParsePKCS8PrivateKey(der)
	if err != nil {
		return nil, errors.New("not a GitHub App private key: use the .pem file GitHub gave you")
	}
	key, ok := parsed.(*rsa.PrivateKey)
	if !ok {
		return nil, errors.New("a GitHub App private key must be an RSA key")
	}
	return key, validAppKey(key)
}

func validAppKey(key *rsa.PrivateKey) error {
	if key.N.BitLen() < 2048 {
		return errors.New("the GitHub App private key is shorter than 2048 bits")
	}
	return key.Validate()
}

// EncodeAppKey returns the compact form kept in the OS vault.
func EncodeAppKey(key *rsa.PrivateKey) string {
	return base64.StdEncoding.EncodeToString(x509.MarshalPKCS1PrivateKey(key))
}

// jwt signs a token GitHub accepts as the App itself for up to nine minutes.
func (a App) jwt(now time.Time) (string, error) {
	if a.ID <= 0 || a.Key == nil {
		return "", errors.New("a GitHub App ID and private key are required")
	}
	enc := base64.RawURLEncoding
	header := enc.EncodeToString([]byte(`{"alg":"RS256","typ":"JWT"}`))
	// Backdated a minute for clock drift; GitHub refuses tokens over ten minutes.
	claims, err := json.Marshal(map[string]any{"iat": now.Add(-time.Minute).Unix(), "exp": now.Add(9 * time.Minute).Unix(), "iss": strconv.FormatInt(a.ID, 10)})
	if err != nil {
		return "", err
	}
	unsigned := header + "." + enc.EncodeToString(claims)
	digest := sha256.Sum256([]byte(unsigned))
	sig, err := rsa.SignPKCS1v15(rand.Reader, a.Key, crypto.SHA256, digest[:])
	if err != nil {
		return "", err
	}
	return unsigned + "." + enc.EncodeToString(sig), nil
}

// AppClient returns a client authenticated as the App, for /app endpoints.
func (a App) AppClient() (*Client, error) {
	token, err := a.jwt(time.Now())
	if err != nil {
		return nil, err
	}
	c, err := NewForHost(token, a.host())
	if err == nil && a.base != "" {
		c.base = a.base
	}
	return c, err
}

func (a App) host() string {
	if a.Host == "" {
		return "github.com"
	}
	return a.Host
}

// Describe reads the App and the installations it can act through.
func (a App) Describe(ctx context.Context) (AppInfo, []Installation, error) {
	c, err := a.AppClient()
	if err != nil {
		return AppInfo{}, nil, err
	}
	var info AppInfo
	if err := c.Get(ctx, "/app", &info); err != nil {
		return AppInfo{}, nil, err
	}
	var installs []Installation
	if err := c.Get(ctx, "/app/installations?per_page=100", &installs); err != nil {
		return AppInfo{}, nil, err
	}
	return info, installs, nil
}

// Installation returns a client that acts through one installation. Its
// token is requested when first needed and renewed shortly before it expires.
// account is where the App is installed, as saved with the profile.
func (a App) Installation(installationID int64, account User, target string) (*Client, error) {
	if installationID <= 0 {
		return nil, errors.New("choose where the GitHub App is installed")
	}
	if _, err := a.jwt(time.Now()); err != nil {
		return nil, err
	}
	c, err := NewForHost("pending", a.host())
	if err != nil {
		return nil, err
	}
	if a.base != "" {
		c.base = a.base
	}
	src := &installationToken{app: a, id: installationID}
	c.tokens = src.get
	c.installation = &Installation{ID: installationID, Account: account, Target: target}
	return c, nil
}

type installationToken struct {
	app     App
	id      int64
	mu      sync.Mutex
	token   string
	expires time.Time
}

func (t *installationToken) get(ctx context.Context) (string, error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.token != "" && time.Until(t.expires) > 5*time.Minute {
		return t.token, nil
	}
	c, err := t.app.AppClient()
	if err != nil {
		return "", err
	}
	var out struct {
		Token     string    `json:"token"`
		ExpiresAt time.Time `json:"expires_at"`
	}
	if err := c.send(ctx, http.MethodPost, fmt.Sprintf("/app/installations/%d/access_tokens", t.id), http.StatusCreated, struct{}{}, &out); err != nil {
		return "", err
	}
	if !validToken(out.Token) {
		return "", errors.New("GitHub returned an unusable installation token")
	}
	t.token, t.expires = out.Token, out.ExpiresAt
	return t.token, nil
}
