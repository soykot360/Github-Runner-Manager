package runners

import (
	"bytes"
	"path/filepath"
	"strings"
)

// within reports whether path is root or lies below it.
func within(path, root string) bool {
	if samePath(path, root) {
		return true
	}
	sep := string(filepath.Separator)
	if !strings.HasSuffix(root, sep) {
		root += sep
	}
	return len(path) > len(root) && samePath(path[:len(root)], root)
}

func lastLines(text string, n int) string {
	lines := bytes.Split([]byte(text), []byte("\n"))
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	return string(bytes.Join(lines, []byte("\n")))
}
