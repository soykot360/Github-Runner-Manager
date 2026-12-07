// Package githubapi provides GitHub Cloud account and runner operations.
package githubapi

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"time"
)

const maxResponse = 16 << 20

type Client struct {
	base  string
	token string
	// tokens, when set, supplies a current token for each request (GitHub App installations).
	tokens func(context.Context) (string, error)
	// installation is set when the client acts as a GitHub App installation.
	installation *Installation
	http         *http.Client
}

type User struct {
	Login string `json:"login"`
	ID    int64  `json:"id"`
}

// New returns a client for the github.com API.
func New(token string) (*Client, error) {
	if !validToken(token) {
		return nil, errors.New("a valid GitHub token or saved account is required")
	}
	return &Client{
		base:  "https://api.github.com",
		token: token,
		http: &http.Client{
			Timeout: 20 * time.Second,
			CheckRedirect: func(_ *http.Request, _ []*http.Request) error {
				return http.ErrUseLastResponse
			},
		},
	}, nil
}

// NewForHost returns a client for host, which must be github.com: saved data
// from versions that managed GitHub Enterprise names its host, and such a host
// is refused here rather than contacted or sent to github.com.
func NewForHost(token, host string) (*Client, error) {
	if host != "" && host != "github.com" {
		return nil, RemovedHost(host)
	}
	return New(token)
}

// RemovedHost explains why a host saved by an older version is not contacted.
func RemovedHost(host string) error {
	return fmt.Errorf("%s is a GitHub Enterprise host; GitHub Runner Manager now manages github.com only and never contacts that host (see docs/migration.md)", host)
}

var legacyHostname = regexp.MustCompile(`^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?(\.[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?)+$`)

// LegacyHost reports whether host is a well-formed GitHub Enterprise hostname
// that older versions saved. It only recognises such data; nothing contacts it.
func LegacyHost(host string) bool {
	return host != "github.com" && legacyHostname.MatchString(host)
}

func validToken(token string) bool {
	return len(token) > 0 && len(token) <= 2560 && strings.IndexFunc(token, func(r rune) bool {
		return r <= ' ' || r > '~'
	}) == -1
}

var namePattern = regexp.MustCompile(`^[A-Za-z0-9_][A-Za-z0-9_.-]{0,99}$`)

func validName(s string) bool {
	return namePattern.MatchString(s) && s != "." && s != ".."
}

func RunnerEndpoint(scope, target string) (string, error) {
	parts := strings.Split(target, "/")
	switch scope {
	case "repo":
		if len(parts) == 2 && validName(parts[0]) && validName(parts[1]) {
			return "/repos/" + parts[0] + "/" + parts[1] + "/actions/runners", nil
		}
	case "org":
		if len(parts) == 1 && validName(parts[0]) {
			return "/orgs/" + parts[0] + "/actions/runners", nil
		}
	}
	return "", errors.New("invalid runner scope or target")
}

func (c *Client) Get(ctx context.Context, endpoint string, dst any) error {
	return c.request(ctx, http.MethodGet, endpoint, http.StatusOK, dst)
}

func (c *Client) request(ctx context.Context, method, endpoint string, expectedStatus int, dst any) error {
	return c.send(ctx, method, endpoint, expectedStatus, nil, dst)
}

// send performs a request with an optional JSON payload; dst may be nil.
func (c *Client) send(ctx context.Context, method, endpoint string, expectedStatus int, payload, dst any) error {
	body, _, err := c.exchange(ctx, method, endpoint, expectedStatus, payload)
	if err != nil || dst == nil {
		return err
	}
	if err := json.Unmarshal(body, dst); err != nil {
		return errors.New("invalid GitHub response")
	}
	return nil
}

func (c *Client) exchange(ctx context.Context, method, endpoint string, expectedStatus int, payload any) ([]byte, http.Header, error) {
	u, err := url.Parse(endpoint)
	if err != nil || u.IsAbs() || u.Host != "" || !strings.HasPrefix(u.Path, "/") || strings.HasPrefix(endpoint, "//") {
		return nil, nil, errors.New("invalid GitHub API endpoint")
	}
	var reqBody io.Reader
	if payload != nil {
		data, err := json.Marshal(payload)
		if err != nil {
			return nil, nil, err
		}
		reqBody = bytes.NewReader(data)
	}
	req, err := http.NewRequestWithContext(ctx, method, c.base+endpoint, reqBody)
	if err != nil {
		return nil, nil, err
	}
	if payload != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	token := c.token
	if c.tokens != nil {
		if token, err = c.tokens(ctx); err != nil {
			return nil, nil, err
		}
	}
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("Accept", "application/vnd.github+json")
	if c.base == "https://api.github.com" {
		req.Header.Set("X-GitHub-Api-Version", "2026-03-10")
	}
	req.Header.Set("User-Agent", "GitHub-Runner-Manager")
	resp, err := c.http.Do(req)
	if err != nil {
		return nil, nil, fmt.Errorf("GitHub connection failed: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != expectedStatus {
		body, _ := io.ReadAll(io.LimitReader(resp.Body, 8192))
		return nil, resp.Header, &AccessError{HTTP: resp.StatusCode, Status: accessStatus(resp.StatusCode, resp.Header, body)}
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxResponse+1))
	if err != nil {
		return nil, resp.Header, err
	}
	if len(body) > maxResponse {
		return nil, resp.Header, errors.New("GitHub response exceeds size limit")
	}
	return body, resp.Header, nil
}

// Self returns who the client acts as. An App installation has no user, so
// it reports the installation's account after proving its token works.
func (c *Client) Self(ctx context.Context) (User, error) {
	if c.installation != nil {
		_, _, err := c.exchange(ctx, http.MethodGet, "/installation/repositories?per_page=1", http.StatusOK, nil)
		return User{Login: c.installation.Account.Login, ID: c.installation.ID}, err
	}
	var user User
	err := c.Get(ctx, "/user", &user)
	return user, err
}

// Repositories lists what the credential can see: the user's repositories,
// or those the App installation was granted.
func (c *Client) Repositories(ctx context.Context) ([]json.RawMessage, error) {
	if c.installation != nil {
		return c.list(ctx, "/installation/repositories", "repositories")
	}
	return c.list(ctx, "/user/repos", "")
}

// Organizations lists the user's organizations, or the installation's
// organization when the App is installed on one.
func (c *Client) Organizations(ctx context.Context) ([]json.RawMessage, error) {
	if c.installation != nil {
		if c.installation.Target != "Organization" {
			return []json.RawMessage{}, nil
		}
		data, err := json.Marshal(c.installation.Account)
		return []json.RawMessage{data}, err
	}
	return c.list(ctx, "/user/orgs", "")
}

// Installation reports the App installation the client acts for, if any.
func (c *Client) Installation() *Installation { return c.installation }

func (c *Client) List(ctx context.Context, endpoint string, runners bool) ([]json.RawMessage, error) {
	if runners {
		return c.list(ctx, endpoint, "runners")
	}
	return c.list(ctx, endpoint, "")
}

func (c *Client) list(ctx context.Context, endpoint, collection string) ([]json.RawMessage, error) {
	all := make([]json.RawMessage, 0)
	for page := 1; page <= 100; page++ {
		var items []json.RawMessage
		path := fmt.Sprintf("%s?per_page=100&page=%d", endpoint, page)
		if collection != "" {
			var result map[string]json.RawMessage
			if err := c.Get(ctx, path, &result); err != nil {
				return nil, err
			}
			if err := json.Unmarshal(result[collection], &items); err != nil {
				return nil, errors.New("invalid GitHub API collection response")
			}
		} else if err := c.Get(ctx, path, &items); err != nil {
			return nil, err
		}
		all = append(all, items...)
		if len(items) < 100 {
			return all, nil
		}
	}
	return nil, errors.New("pagination safety limit reached")
}

// BearerToken returns the token requests use now, fetching a fresh App
// installation token when needed. Callers must keep it out of logs and state.
func (c *Client) BearerToken(ctx context.Context) (string, error) {
	if c.tokens != nil {
		return c.tokens(ctx)
	}
	return c.token, nil
}
