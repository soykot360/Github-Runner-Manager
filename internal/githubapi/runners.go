package githubapi

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"strconv"
	"time"
)

type Runner struct {
	ID        int64         `json:"id"`
	Name      string        `json:"name"`
	OS        string        `json:"os"`
	Status    string        `json:"status"`
	Busy      bool          `json:"busy"`
	Ephemeral *bool         `json:"ephemeral,omitempty"`
	Version   string        `json:"version,omitempty"`
	Labels    []RunnerLabel `json:"labels"`
}

type RunnerLabel struct {
	ID   int64  `json:"id"`
	Name string `json:"name"`
	Type string `json:"type"`
}

func (c *Client) InspectRunner(ctx context.Context, scope, target, runnerID string) (Runner, error) {
	base, err := RunnerEndpoint(scope, target)
	if err != nil {
		return Runner{}, err
	}
	id, err := strconv.ParseInt(runnerID, 10, 64)
	if err != nil || id < 1 || strconv.FormatInt(id, 10) != runnerID {
		return Runner{}, errors.New("runner ID must be a positive decimal integer")
	}
	var runner Runner
	if err := c.Get(ctx, base+"/"+runnerID, &runner); err != nil {
		return Runner{}, err
	}
	if runner.ID != id || runner.Name == "" || runner.Status == "" || runner.Labels == nil {
		return Runner{}, errors.New("GitHub returned invalid details for the requested runner")
	}
	return runner, nil
}

type RunnerGroup struct {
	ID                       int64  `json:"id"`
	Name                     string `json:"name"`
	Visibility               string `json:"visibility"`
	Default                  bool   `json:"default"`
	Inherited                bool   `json:"inherited"`
	AllowsPublicRepositories bool   `json:"allows_public_repositories"`
}

func (c *Client) RunnerGroups(ctx context.Context, scope, target string) ([]RunnerGroup, error) {
	if !validName(target) {
		return nil, errors.New("invalid runner group target")
	}
	var prefix string
	switch scope {
	case "org":
		prefix = "/orgs/"
	case "enterprise":
		prefix = "/enterprises/"
	default:
		return nil, errors.New("runner groups require an organization or enterprise")
	}
	items, err := c.list(ctx, prefix+target+"/actions/runner-groups", "runner_groups")
	if err != nil {
		return nil, err
	}
	groups := make([]RunnerGroup, len(items))
	for i, item := range items {
		if err := json.Unmarshal(item, &groups[i]); err != nil {
			return nil, errors.New("invalid GitHub runner group")
		}
	}
	return groups, nil
}

// RunnerToken carries a short-lived secret supplied by GitHub. Use Value
// only at the registration boundary, through the runner's protected input.
type RunnerToken struct {
	secret    string
	ExpiresAt time.Time `json:"expires_at"`
}

func (t RunnerToken) Value() string { return t.secret }
func (RunnerToken) String() string  { return "[redacted runner token]" }
func (RunnerToken) GoString() string {
	return "[redacted runner token]"
}

func (c *Client) RegistrationToken(ctx context.Context, scope, target string) (RunnerToken, error) {
	return c.tokenFor(ctx, scope, target, "registration-token")
}

func (c *Client) RemovalToken(ctx context.Context, scope, target string) (RunnerToken, error) {
	return c.tokenFor(ctx, scope, target, "remove-token")
}

var tokenRetryDelay = 2 * time.Second

func (c *Client) tokenFor(ctx context.Context, scope, target, action string) (RunnerToken, error) {
	base, err := RunnerEndpoint(scope, target)
	if err != nil {
		return RunnerToken{}, err
	}
	var result struct {
		Token     string    `json:"token"`
		ExpiresAt time.Time `json:"expires_at"`
	}
	for attempt := 1; ; attempt++ {
		err = c.request(ctx, http.MethodPost, base+"/"+action, http.StatusCreated, &result)
		var access *AccessError
		// A new token is harmless to ask for again, and GitHub sometimes answers 5xx.
		if err == nil || !errors.As(err, &access) || access.HTTP < 500 || attempt == 3 {
			break
		}
		select {
		case <-ctx.Done():
			return RunnerToken{}, ctx.Err()
		case <-time.After(time.Duration(attempt) * tokenRetryDelay):
		}
	}
	if err != nil {
		return RunnerToken{}, err
	}
	if !validToken(result.Token) || !result.ExpiresAt.After(time.Now()) {
		return RunnerToken{}, errors.New("GitHub returned an invalid or expired runner token")
	}
	return RunnerToken{secret: result.Token, ExpiresAt: result.ExpiresAt}, nil
}
