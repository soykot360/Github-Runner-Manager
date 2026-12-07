package githubapi

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
)

func TestManageRequests(t *testing.T) {
	var calls []string
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		body, _ := io.ReadAll(r.Body)
		calls = append(calls, r.Method+" "+r.URL.Path+" "+string(body))
		switch {
		case r.URL.Path == "/repos/o/r/actions/runners/5/labels":
			_, _ = w.Write([]byte(`{"labels":[{"id":1,"name":"self-hosted","type":"read-only"},{"id":2,"name":"gpu","type":"custom"}]}`))
		case r.URL.Path == "/repos/o/app":
			_, _ = w.Write([]byte(`{"id":99}`))
		case r.URL.Path == "/repos/o/r/actions/runs":
			_, _ = w.Write([]byte(`{"workflow_runs":[{"id":3}]}`))
		case r.URL.Path == "/repos/o/r/actions/runs/3/jobs":
			_, _ = w.Write([]byte(`{"jobs":[{"id":8,"runner_name":"mine","html_url":"https://github.com/o/r/actions/runs/3/job/8"},{"id":9,"runner_name":"other"}]}`))
		default:
			w.WriteHeader(http.StatusNoContent)
		}
	}))
	defer server.Close()
	c, _ := New("test-only")
	c.base = server.URL
	ctx := context.Background()

	labels, err := c.SetLabels(ctx, "repo", "o/r", "5", []string{"gpu"})
	if err != nil || len(labels) != 2 || labels[0].Type != "read-only" {
		t.Fatalf("SetLabels = %+v, %v", labels, err)
	}
	if _, err := c.SetLabels(ctx, "repo", "o/r", "5", []string{"bad label"}); err == nil {
		t.Fatal("invalid label accepted")
	}
	if err := c.DeleteRunner(ctx, "org", "acme", "5"); err != nil {
		t.Fatal(err)
	}
	if err := c.DeleteRunner(ctx, "org", "acme", "05"); err == nil {
		t.Fatal("non-canonical runner ID accepted")
	}
	if err := c.SetGroupMembership(ctx, "org", "acme", 4, 5, false); err != nil {
		t.Fatal(err)
	}
	if err := c.SetGroupMembership(ctx, "repo", "o/r", 4, 5, true); err == nil {
		t.Fatal("repository runner groups accepted")
	}
	if err := c.SetGroupRepository(ctx, "acme", 4, "o/app", true); err != nil {
		t.Fatal(err)
	}
	jobs, err := c.RunnerJobs(ctx, "o/r", "mine", 0)
	if err != nil || len(jobs) != 1 || jobs[0].ID != 8 {
		t.Fatalf("RunnerJobs = %+v, %v", jobs, err)
	}
	want := []string{
		`PUT /repos/o/r/actions/runners/5/labels {"labels":["gpu"]}`,
		"DELETE /orgs/acme/actions/runners/5 ",
		"DELETE /orgs/acme/actions/runner-groups/4/runners/5 ",
		"GET /repos/o/app ",
		"PUT /orgs/acme/actions/runner-groups/4/repositories/99 ",
	}
	got := strings.Join(calls, "\n")
	for _, w := range want {
		if !strings.Contains(got, w) {
			t.Errorf("missing call %q in\n%s", w, got)
		}
	}
	if RequiredPermission("enterprise") != "" || RequiredPermission("org") == "" || RequiredPermission("other") != "" {
		t.Fatal("RequiredPermission")
	}
}
