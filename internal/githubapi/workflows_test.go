package githubapi

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
)

func TestWorkflowOperations(t *testing.T) {
	var calls []string
	var body map[string]any
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		calls = append(calls, r.Method+" "+r.URL.Path)
		switch r.Method + " " + r.URL.Path {
		case "GET /repos/acme/app/actions/runs":
			if r.URL.Query().Get("status") != "in_progress" {
				t.Errorf("status filter: %s", r.URL.RawQuery)
			}
			fmt.Fprint(w, `{"workflow_runs":[{"id":7,"status":"in_progress","head_branch":"main","display_title":"probe x1"}]}`)
		case "POST /repos/acme/app/actions/workflows/build.yml/dispatches":
			_ = json.NewDecoder(r.Body).Decode(&body)
			fmt.Fprint(w, `{"workflow_run_id":42,"html_url":"https://github.com/acme/app/actions/runs/42"}`)
		case "POST /repos/acme/app/actions/workflows/legacy.yml/dispatches": // GHES: no run details
			w.WriteHeader(http.StatusNoContent)
		case "POST /repos/acme/app/actions/runs/7/cancel":
			w.WriteHeader(http.StatusAccepted)
		case "POST /repos/acme/app/actions/runs/7/rerun-failed-jobs":
			w.WriteHeader(http.StatusCreated)
		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer server.Close()
	c := &Client{base: server.URL, token: "t", http: server.Client()}
	ctx := context.Background()
	runs, err := c.WorkflowRuns(ctx, "acme/app", "in_progress", 5)
	if err != nil || len(runs) != 1 || runs[0].ID != 7 || runs[0].Title != "probe x1" {
		t.Fatalf("runs: %+v %v", runs, err)
	}
	if id, err := c.DispatchWorkflow(ctx, "acme/app", "build.yml", "main", map[string]string{"target": "prod"}); err != nil || id != 42 {
		t.Fatalf("dispatch: %d %v", id, err)
	}
	if id, err := c.DispatchWorkflow(ctx, "acme/app", "legacy.yml", "main", nil); err != nil || id != 0 {
		t.Fatalf("a 204 dispatch is a success without a run ID: %d %v", id, err)
	}
	if body["ref"] != "main" || body["inputs"].(map[string]any)["target"] != "prod" {
		t.Fatalf("dispatch body: %v", body)
	}
	if err := c.CancelRun(ctx, "acme/app", 7); err != nil {
		t.Fatal(err)
	}
	if err := c.RerunRun(ctx, "acme/app", 7, true); err != nil {
		t.Fatal(err)
	}
	for _, bad := range []struct{ wf, ref string }{{"../x.yml", "main"}, {"build.yml", "a..b"}, {"build.sh", "main"}} {
		if _, err := c.DispatchWorkflow(ctx, "acme/app", bad.wf, bad.ref, nil); err == nil {
			t.Errorf("accepted %v", bad)
		}
	}
	if len(calls) != 5 {
		t.Fatalf("invalid requests must not reach GitHub: %v", calls)
	}
}
