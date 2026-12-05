package githubapi

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/url"
	"regexp"
	"strconv"
	"strings"
)

// RequiredPermission names what a saved account needs to manage runners at a
// scope, from GitHub's REST documentation for the runner endpoints.
func RequiredPermission(scope string) string {
	switch scope {
	case "repo":
		return "Classic token: repo. Fine-grained token or GitHub App: repository Administration (write)"
	case "org":
		return "Classic token: admin:org. Fine-grained token or GitHub App: organization Self-hosted runners (write)"
	case "enterprise":
		return "Classic token: manage_runners:enterprise. Fine-grained tokens are not accepted"
	}
	return ""
}

func runnerPath(scope, target, runnerID string) (string, error) {
	base, err := RunnerEndpoint(scope, target)
	if err != nil {
		return "", err
	}
	id, err := strconv.ParseInt(runnerID, 10, 64)
	if err != nil || id < 1 || strconv.FormatInt(id, 10) != runnerID {
		return "", errors.New("runner ID must be a positive decimal integer")
	}
	return base + "/" + runnerID, nil
}

var labelPattern = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9._-]{0,99}$`)

// SetLabels replaces a runner's custom labels. GitHub keeps the built-in
// read-only labels (self-hosted, OS, architecture) on its own.
func (c *Client) SetLabels(ctx context.Context, scope, target, runnerID string, labels []string) ([]RunnerLabel, error) {
	path, err := runnerPath(scope, target, runnerID)
	if err != nil {
		return nil, err
	}
	for _, l := range labels {
		if !labelPattern.MatchString(l) {
			return nil, errors.New("labels use letters, digits, dot, dash or underscore, up to 100 characters")
		}
	}
	if labels == nil {
		labels = []string{}
	}
	var result struct {
		Labels []RunnerLabel `json:"labels"`
	}
	if err := c.send(ctx, http.MethodPut, path+"/labels", http.StatusOK, map[string][]string{"labels": labels}, &result); err != nil {
		return nil, err
	}
	return result.Labels, nil
}

// DeleteRunner removes a runner from GitHub. It works when the host is gone.
func (c *Client) DeleteRunner(ctx context.Context, scope, target, runnerID string) error {
	path, err := runnerPath(scope, target, runnerID)
	if err != nil {
		return err
	}
	return c.send(ctx, http.MethodDelete, path, http.StatusNoContent, nil, nil)
}

func groupPath(scope, target string, groupID int64) (string, error) {
	if groupID < 1 || !validName(target) {
		return "", errors.New("invalid runner group")
	}
	switch scope {
	case "org":
		return "/orgs/" + target + "/actions/runner-groups/" + strconv.FormatInt(groupID, 10), nil
	case "enterprise":
		return "/enterprises/" + target + "/actions/runner-groups/" + strconv.FormatInt(groupID, 10), nil
	}
	return "", errors.New("runner groups require an organization or enterprise")
}

// SetGroupMembership adds a runner to a group or removes it; a runner that
// leaves a non-default group returns to the default group.
func (c *Client) SetGroupMembership(ctx context.Context, scope, target string, groupID, runnerID int64, member bool) error {
	path, err := groupPath(scope, target, groupID)
	if err != nil || runnerID < 1 {
		return errors.Join(err, errors.New("invalid runner group or runner ID"))
	}
	method := http.MethodPut
	if !member {
		method = http.MethodDelete
	}
	return c.send(ctx, method, path+"/runners/"+strconv.FormatInt(runnerID, 10), http.StatusNoContent, nil, nil)
}

// SetGroupRepository grants or revokes one repository's use of an
// organization runner group whose visibility is "selected".
func (c *Client) SetGroupRepository(ctx context.Context, org string, groupID int64, repository string, allowed bool) error {
	path, err := groupPath("org", org, groupID)
	if err != nil {
		return err
	}
	parts := strings.Split(repository, "/")
	if len(parts) != 2 || !validName(parts[0]) || !validName(parts[1]) {
		return errors.New("repository must be OWNER/NAME")
	}
	var repo struct {
		ID int64 `json:"id"`
	}
	if err := c.Get(ctx, "/repos/"+repository, &repo); err != nil {
		return err
	}
	if repo.ID < 1 {
		return errors.New("GitHub returned an invalid repository")
	}
	method := http.MethodPut
	if !allowed {
		method = http.MethodDelete
	}
	return c.send(ctx, method, path+"/repositories/"+strconv.FormatInt(repo.ID, 10), http.StatusNoContent, nil, nil)
}

// Job is a workflow job as shown in runner activity.
type Job struct {
	ID          int64  `json:"id"`
	Name        string `json:"name"`
	Status      string `json:"status"`
	Conclusion  string `json:"conclusion"`
	Workflow    string `json:"workflow_name"`
	Branch      string `json:"head_branch"`
	RunnerName  string `json:"runner_name"`
	StartedAt   string `json:"started_at"`
	CompletedAt string `json:"completed_at"`
	URL         string `json:"html_url"`
}

// RunnerJobs lists the recent jobs a named runner ran in one repository.
// GitHub has no per-runner job endpoint, so this scans the latest runs.
func (c *Client) RunnerJobs(ctx context.Context, repository, runnerName string, runs int) ([]Job, error) {
	parts := strings.Split(repository, "/")
	if len(parts) != 2 || !validName(parts[0]) || !validName(parts[1]) || runnerName == "" {
		return nil, errors.New("job activity needs OWNER/NAME and a runner name")
	}
	if runs < 1 || runs > 50 {
		runs = 10
	}
	var list struct {
		Runs []struct {
			ID int64 `json:"id"`
		} `json:"workflow_runs"`
	}
	if err := c.Get(ctx, "/repos/"+repository+"/actions/runs?per_page="+strconv.Itoa(runs), &list); err != nil {
		return nil, err
	}
	jobs := []Job{}
	for _, run := range list.Runs {
		var page struct {
			Jobs []json.RawMessage `json:"jobs"`
		}
		if err := c.Get(ctx, "/repos/"+repository+"/actions/runs/"+strconv.FormatInt(run.ID, 10)+"/jobs?per_page=100", &page); err != nil {
			return nil, err
		}
		for _, raw := range page.Jobs {
			var j Job
			if json.Unmarshal(raw, &j) == nil && j.RunnerName == runnerName {
				if u, err := url.Parse(j.URL); err != nil || u.Scheme != "https" {
					j.URL = ""
				}
				jobs = append(jobs, j)
			}
		}
	}
	return jobs, nil
}

// JITConfig is a single-use runner registration. Encoded is a secret: it
// holds the runner's credentials.
type JITConfig struct {
	Runner  Runner `json:"runner"`
	Encoded string `json:"encoded_jit_config"`
}

// GenerateJITConfig registers a runner that takes exactly one job.
func (c *Client) GenerateJITConfig(ctx context.Context, scope, target, name string, groupID int64, labels []string, workFolder string) (JITConfig, error) {
	base, err := RunnerEndpoint(scope, target)
	if err != nil {
		return JITConfig{}, err
	}
	for _, l := range labels {
		if !labelPattern.MatchString(l) {
			return JITConfig{}, errors.New("labels use letters, digits, dot, dash or underscore, up to 100 characters")
		}
	}
	if groupID < 1 || len(labels) == 0 {
		return JITConfig{}, errors.New("a JIT runner needs a runner group and at least one label")
	}
	var cfg JITConfig
	body := map[string]any{"name": name, "runner_group_id": groupID, "labels": labels, "work_folder": workFolder}
	if err := c.send(ctx, http.MethodPost, base+"/generate-jitconfig", http.StatusCreated, body, &cfg); err != nil {
		return JITConfig{}, err
	}
	if cfg.Encoded == "" || cfg.Runner.ID < 1 {
		return JITConfig{}, errors.New("GitHub returned an invalid JIT configuration")
	}
	return cfg, nil
}
