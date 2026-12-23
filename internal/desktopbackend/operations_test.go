package desktopbackend

import (
	"errors"
	"testing"

	"github.com/soykot360/Github-Runner-Manager/internal/runners"
)

func TestBulkResultsKeepsEachRunnersFailure(t *testing.T) {
	summary := errors.New("1 of 2 operations failed")
	partial := []runners.HelperResult{{}, {Error: "a job is running"}}
	got, err := bulkResults(partial, summary, 2)
	if err != nil || len(got) != 2 || got[1].Error != "a job is running" {
		t.Fatalf("complete results: got %v, %v", got, err)
	}
	if _, err := bulkResults(nil, summary, 2); err == nil {
		t.Fatal("a call without a result per runner must fail")
	}
}
