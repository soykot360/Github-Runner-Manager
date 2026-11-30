// Package githubapi provides read-only GitHub Cloud discovery.
package githubapi

import (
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
	http  *http.Client
}

type User struct {
	Login string `json:"login"`
	ID    int64  `json:"id"`
}

func New(token string) (*Client, error) {
	if token == "" || strings.ContainsAny(token, "\r\n") {
		return nil, errors.New("valid GHRUNNER_TOKEN is required")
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
	u, err := url.Parse(endpoint)
	if err != nil || u.IsAbs() || u.Host != "" || !strings.HasPrefix(u.Path, "/") || strings.HasPrefix(endpoint, "//") {
		return errors.New("invalid GitHub API endpoint")
	}
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, c.base+endpoint, nil)
	if err != nil {
		return err
	}
	req.Header.Set("Authorization", "Bearer "+c.token)
	req.Header.Set("Accept", "application/vnd.github+json")
	req.Header.Set("X-GitHub-Api-Version", "2022-11-28")
	req.Header.Set("User-Agent", "ghrunner-development")
	resp, err := c.http.Do(req)
	if err != nil {
		return fmt.Errorf("GitHub request failed: %w", err)
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("GitHub API HTTP %d; check credentials, access or rate limits", resp.StatusCode)
	}
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxResponse+1))
	if err != nil {
		return err
	}
	if len(body) > maxResponse {
		return errors.New("GitHub response exceeds size limit")
	}
	return json.Unmarshal(body, dst)
}

func (c *Client) List(ctx context.Context, endpoint string, runners bool) ([]json.RawMessage, error) {
	all := make([]json.RawMessage, 0)
	for page := 1; page <= 100; page++ {
		var items []json.RawMessage
		path := fmt.Sprintf("%s?per_page=100&page=%d", endpoint, page)
		if runners {
			var result struct {
				Runners []json.RawMessage `json:"runners"`
			}
			if err := c.Get(ctx, path, &result); err != nil {
				return nil, err
			}
			items = result.Runners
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
