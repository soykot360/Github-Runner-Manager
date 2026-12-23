//go:build windows

package runners

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestTmpTiming(t *testing.T) {
	if os.Getenv("GHRM_WINDOWS_HOST_TEST") != "1" {
		t.Skip()
	}
	h := windowsHost{}
	a, err := h.CreateUser("ghrmtiming", "")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = h.DeleteUser(a) })
	old := Base
	Base = filepath.Join(t.TempDir(), "ghrm")
	t.Cleanup(func() { Base = old })
	if err := ensureStateDir(); err != nil {
		t.Fatal(err)
	}
	root := os.Getenv("SystemRoot")
	ps := filepath.Join(root, `System32\WindowsPowerShell\v1.0\powershell.exe`)
	run := func(label string, env []string, name string, args ...string) {
		ctx, cancel := context.WithTimeout(context.Background(), 90*time.Second)
		defer cancel()
		start := time.Now()
		out, err := h.RunAs(ctx, a, root, env, name, args...)
		t.Logf("TIMING %-22s %6.2fs err=%v %.200s", label, time.Since(start).Seconds(), err, strings.TrimSpace(out))
	}
	script := func(label, s string, env ...string) {
		run(label, append(env, "GHRM_SCRIPT="+s), ps, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", "& ([scriptblock]::Create($env:GHRM_SCRIPT))")
	}
	item := `$i = Get-Item -LiteralPath C:\Windows -Force; [Console]::Out.Write($i.Name)`
	full := `Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Management\Microsoft.PowerShell.Management.psd1"; `
	work := filepath.Join(Base, "work")
	if err := os.Mkdir(work, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := giveTo(work, a); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		script("ps, .NET only", `[Console]::Out.Write([IO.Directory]::Exists('C:\Windows'))`)
		script("import by path", full+item)
		script("import by name", `Import-Module Microsoft.PowerShell.Management; `+item)
		script("cache path set", item, "PSModuleAnalysisCachePath="+filepath.Join(work, "cache"))
		script("no autoload+import", `$PSModuleAutoLoadingPreference = 'None'; `+full+item)
		script("profile folders set", item, "LOCALAPPDATA="+work, "APPDATA="+work, "USERPROFILE="+work)
	}
}
