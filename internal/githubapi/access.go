package githubapi

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/http"
	"regexp"
	"strings"
	"time"
)

type AccessError struct {
	HTTP   int
	Status string
}

func (e *AccessError) Error() string {
	hint := map[string]string{
		"invalid_credential":             "credential is invalid, expired or revoked",
		"sso_required":                   "authorize the credential for the organization's SAML SSO",
		"rate_limited":                   "rate limited; wait before retrying",
		"organization_approval_required": "the organization must approve this token",
		"missing_or_hidden":              "resource is missing or hidden from this credential",
		"missing_permission":             "permission, membership or organization policy prevents access",
	}
	if detail := hint[e.Status]; detail != "" {
		return fmt.Sprintf("GitHub API HTTP %d: %s", e.HTTP, detail)
	}
	return fmt.Sprintf("GitHub API HTTP %d", e.HTTP)
}

func accessStatus(status int, headers http.Header, body []byte) string {
	var response struct{ Message string }
	_ = json.Unmarshal(body, &response)
	message := strings.ToLower(response.Message)
	switch {
	case status == http.StatusUnauthorized:
		return "invalid_credential"
	case status == http.StatusTooManyRequests || status == http.StatusForbidden &&
		(headers.Get("X-RateLimit-Remaining") == "0" || headers.Get("Retry-After") != "" ||
			strings.Contains(message, "rate limit")):
		return "rate_limited"
	case status == http.StatusForbidden && strings.Contains(headers.Get("X-GitHub-SSO"), "required"):
		return "sso_required"
	case status == http.StatusForbidden && strings.Contains(message, "approval") &&
		(strings.Contains(message, "pending") || strings.Contains(message, "awaiting") || strings.Contains(message, "requires")):
		return "organization_approval_required"
	case status == http.StatusNotFound:
		return "missing_or_hidden"
	case status == http.StatusForbidden:
		return "missing_permission"
	default:
		return "unverified"
	}
}

type Capability struct {
	Feature  string `json:"feature"`
	Status   string `json:"status"`
	Required string `json:"required,omitempty"`
	Detail   string `json:"detail,omitempty"`
}

type AccessReport struct {
	User         User         `json:"user"`
	ExpiresAt    string       `json:"expires_at,omitempty"`
	Capabilities []Capability `json:"capabilities"`
}

var permissionHeader = regexp.MustCompile(`^[A-Za-z0-9_,;= -]{1,256}$`)

func (c *Client) ValidateAccess(ctx context.Context, scope, owner, repository string) (AccessReport, error) {
	var report AccessReport
	var prefix, target string
	if scope != "identity" {
		target = owner
		if scope == "repo" {
			target += "/" + repository
		}
		endpoint, err := RunnerEndpoint(scope, target)
		if err != nil {
			return report, err
		}
		prefix = strings.TrimSuffix(endpoint, "/actions/runners")
	}
	identityPath := "/user"
	if c.installation != nil {
		identityPath = "/installation/repositories?per_page=1"
	}
	body, headers, err := c.exchange(ctx, http.MethodGet, identityPath, http.StatusOK, nil)
	if err != nil {
		return report, err
	}
	if c.installation != nil {
		report.User = User{Login: c.installation.Account.Login, ID: c.installation.ID}
	} else if err := json.Unmarshal(body, &report.User); err != nil || report.User.ID <= 0 || report.User.Login == "" {
		return AccessReport{}, errors.New("GitHub returned an invalid account identity")
	}
	for _, layout := range []string{time.RFC3339, "2006-01-02 15:04:05 MST", time.RFC1123} {
		if expires, err := time.Parse(layout, headers.Get("GitHub-Authentication-Token-Expiration")); err == nil {
			report.ExpiresAt = expires.UTC().Format(time.RFC3339)
			break
		}
	}
	report.Capabilities = []Capability{{Feature: "GitHub identity", Status: "available"}}
	probe := func(feature, endpoint string) {
		_, headers, err := c.exchange(ctx, http.MethodGet, endpoint, http.StatusOK, nil)
		result := Capability{Feature: feature, Status: "available"}
		var denied *AccessError
		switch {
		case errors.As(err, &denied):
			result.Status = denied.Status
			result.Detail = denied.Error()
		case err != nil:
			result.Status = "unverified"
			result.Detail = "GitHub could not be reached or returned an unreadable response. Check your connection before retrying"
		}
		if hint := headers.Get("X-Accepted-GitHub-Permissions"); permissionHeader.MatchString(hint) {
			result.Required = hint
		}
		report.Capabilities = append(report.Capabilities, result)
	}
	if scope == "identity" {
		if c.installation != nil {
			probe("View repositories", "/installation/repositories?per_page=1")
		} else {
			probe("View repositories", "/user/repos?per_page=1")
			probe("View organizations", "/user/orgs?per_page=1")
		}
		report.Capabilities = append(report.Capabilities,
			Capability{Feature: "View runners and groups", Status: "unverified", Detail: "Check access to a specific repository, organization or enterprise"},
			Capability{Feature: "Register or remove runners, change labels or groups", Status: "unverified", Detail: "Check access to a specific repository, organization or enterprise"},
			Capability{Feature: "Runner job activity", Status: "unverified", Detail: "Check access to a specific repository"})
		return report, nil
	}
	if scope != "enterprise" {
		probe("Resource visibility", prefix)
	} else {
		report.Capabilities = append(report.Capabilities, Capability{Feature: "Enterprise visibility", Status: "unverified", Detail: "Runner inventory is the applicable enterprise access probe"})
	}
	probe("Runner inventory", prefix+"/actions/runners?per_page=1")
	report.Capabilities = append(report.Capabilities, Capability{Feature: "Write access", Status: "unverified", Detail: "Read-only probes cannot prove permission to mutate resources"})
	if scope != "repo" {
		probe("Runner group inventory", prefix+"/actions/runner-groups?per_page=1")
	}
	report.Capabilities = append(report.Capabilities, Capability{Feature: "Register, remove and relabel runners", Status: "unverified", Required: RequiredPermission(scope),
		Detail: "Read-only probes cannot prove write access. GitHub checks it when a token is requested"})
	return report, nil
}
