//go:build linux || darwin

package runners

import "context"

// runAsScript changes the runner's own tool cache as the runner user, so a
// path the runner controls is never written by root. Paths are passed as
// arguments, never spliced into the script.
func runAsScript(ctx context.Context, h Host, a Account, mode, dst, src string) (string, error) {
	scripts := map[string]string{
		"link":   `mkdir -p "$(dirname "$1")" && rm -rf "$1" "$1.complete" && ln -s "$2" "$1" && touch "$1.complete"`,
		"copy":   `mkdir -p "$(dirname "$1")" && rm -rf "$1" "$1.complete" && cp -R "$2" "$1" && touch "$1.complete"`,
		"remove": `rm -rf "$1" "$1.complete"`,
	}
	return h.RunAs(ctx, a, "/", nil, "/bin/sh", "-c", scripts[mode], "sh", dst, src)
}
