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

// WorkflowRun is one run of a workflow.
type WorkflowRun struct {
	ID         int64  `json:"id"`
	Name       string `json:"name"`
	Title      string `json:"display_title"` // the run-name, when the workflow sets one
	Status     string `json:"status"`
	Conclusion string `json:"conclusion"`
	Branch     string `json:"head_branch"`
	SHA        string `json:"head_sha"`
	Event      string `json:"event"`
	URL        string `json:"html_url"`
	Created    string `json:"created_at"`
	Attempt    int    `json:"run_attempt"`
}

var (
	workflowFile = regexp.MustCompile(`^([0-9]+|[A-Za-z0-9._-]+\.ya?ml)$`)
	gitRef       = regexp.MustCompile(`^[A-Za-z0-9._/-]{1,255}$`)
	inputName    = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_-]{0,99}$`)
)

func repoPath(repository string) (string, error) {
	parts := strings.Split(repository, "/")
	if len(parts) != 2 || !validName(parts[0]) || !validName(parts[1]) {
		return "", errors.New("repository must be OWNER/NAME")
	}
	return "/repos/" + repository, nil
}

// WorkflowRuns lists recent runs; status filters (queued, in_progress, completed, …).
func (c *Client) WorkflowRuns(ctx context.Context, repository, status string, count int) ([]WorkflowRun, error) {
	base, err := repoPath(repository)
	if err != nil {
		return nil, err
	}
	if count < 1 || count > 100 {
		count = 20
	}
	q := "?per_page=" + strconv.Itoa(count)
	if status != "" {
		q += "&status=" + url.QueryEscape(status)
	}
	var list struct {
		Runs []WorkflowRun `json:"workflow_runs"`
	}
	if err := c.Get(ctx, base+"/actions/runs"+q, &list); err != nil {
		return nil, err
	}
	if list.Runs == nil {
		list.Runs = []WorkflowRun{}
	}
	return list.Runs, nil
}

// DispatchWorkflow starts a workflow that has a workflow_dispatch trigger and
// returns the new run's ID. GitHub reports it from API version 2026-03-10 on;
// GitHub Enterprise Server answers 204 without one, and the ID is then 0.
func (c *Client) DispatchWorkflow(ctx context.Context, repository, workflow, ref string, inputs map[string]string) (int64, error) {
	base, err := repoPath(repository)
	if err != nil {
		return 0, err
	}
	if !workflowFile.MatchString(workflow) || !gitRef.MatchString(ref) || strings.Contains(ref, "..") {
		return 0, errors.New("name the workflow by file name (build.yml) or ID, and a branch or tag")
	}
	for k := range inputs {
		if !inputName.MatchString(k) {
			return 0, errors.New("invalid workflow input name " + strconv.Quote(k))
		}
	}
	body := map[string]any{"ref": ref}
	if len(inputs) > 0 {
		body["inputs"] = inputs
	}
	data, _, err := c.exchange(ctx, http.MethodPost, base+"/actions/workflows/"+url.PathEscape(workflow)+"/dispatches", http.StatusOK, body)
	var access *AccessError
	if errors.As(err, &access) && access.HTTP == http.StatusNoContent {
		return 0, nil
	}
	if err != nil {
		return 0, err
	}
	var run struct {
		ID int64 `json:"workflow_run_id"`
	}
	if json.Unmarshal(data, &run) != nil {
		return 0, errors.New("invalid GitHub response")
	}
	return run.ID, nil
}

// CancelRun cancels a queued or running workflow run.
func (c *Client) CancelRun(ctx context.Context, repository string, runID int64) error {
	base, err := repoPath(repository)
	if err != nil || runID < 1 {
		return errors.Join(err, errors.New("invalid run"))
	}
	return c.send(ctx, http.MethodPost, base+"/actions/runs/"+strconv.FormatInt(runID, 10)+"/cancel", http.StatusAccepted, nil, nil)
}

// RerunRun runs a finished workflow run again, or only its failed jobs.
func (c *Client) RerunRun(ctx context.Context, repository string, runID int64, failedOnly bool) error {
	base, err := repoPath(repository)
	if err != nil || runID < 1 {
		return errors.Join(err, errors.New("invalid run"))
	}
	path := "/rerun"
	if failedOnly {
		path = "/rerun-failed-jobs"
	}
	return c.send(ctx, http.MethodPost, base+"/actions/runs/"+strconv.FormatInt(runID, 10)+path, http.StatusCreated, nil, nil)
}
