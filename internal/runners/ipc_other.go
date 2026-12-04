//go:build !linux && !darwin

package runners

import "context"

// HelperRequest mirrors the Unix helper request so callers compile everywhere.
type HelperRequest struct {
	Op      string         `json:"op"`
	Request *Request       `json:"request,omitempty"`
	Token   string         `json:"token,omitempty"`
	Name    string         `json:"name,omitempty"`
	Action  string         `json:"action,omitempty"`
	Force   bool           `json:"force,omitempty"`
	Remove  *RemoveOptions `json:"remove,omitempty"`
	Lines   int            `json:"lines,omitempty"`
}

type HelperResult struct {
	Record *Record `json:"record,omitempty"`
	Text   string  `json:"text,omitempty"`
	Error  string  `json:"error,omitempty"`
}

var HelperCommand = func(exe, socket string) []string { return []string{exe, "helper", "--socket", socket} }

func Call(context.Context, HelperRequest, Progress) (HelperResult, error) {
	return HelperResult{}, errHostUnsupported
}

func Serve(context.Context, string) error { return errHostUnsupported }
