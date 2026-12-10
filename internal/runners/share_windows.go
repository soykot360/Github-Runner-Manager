package runners

import "context"

// Windows keeps a private copy of the runner files per runner.
var sharePackages = false

func shareRunnerFiles(context.Context, string, string) error { return nil }
func pruneSharedFiles(context.Context) error                 { return nil }
