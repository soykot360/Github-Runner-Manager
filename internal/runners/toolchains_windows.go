package runners

import (
	"context"
	"os"
	"path/filepath"
	"strings"
)

func psQuote(s string) string { return "'" + strings.ReplaceAll(s, "'", "''") + "'" }

// runAsScript changes the runner's own tool cache as the runner account.
// Links are junctions; removing one never touches the shared copy.
func runAsScript(ctx context.Context, h Host, a Account, mode, dst, src string) (string, error) {
	d, s, done := psQuote(dst), psQuote(src), psQuote(dst+".complete")
	// .NET deletes, not Remove-Item: as a runner account, Remove-Item is
	// refused files the account may delete. A junction is deleted, never followed.
	clear := `$i = Get-Item -LiteralPath ` + d + ` -Force -ErrorAction SilentlyContinue; if ($i) { if ($i.Attributes -band [IO.FileAttributes]::ReparsePoint) { $i.Delete() } else { $i.Delete($true) } }; if ([IO.File]::Exists(` + done + `)) { [IO.File]::Delete(` + done + `) }`
	make := `New-Item -ItemType Directory -Force -Path ` + psQuote(filepath.Dir(dst)) + ` | Out-Null`
	script := map[string]string{
		"link":   make + `; ` + clear + `; New-Item -ItemType Junction -Path ` + d + ` -Target ` + s + ` | Out-Null; New-Item -ItemType File -Force -Path ` + done + ` | Out-Null`,
		"copy":   make + `; ` + clear + `; Copy-Item -Recurse -LiteralPath ` + s + ` -Destination ` + d + `; New-Item -ItemType File -Force -Path ` + done + ` | Out-Null`,
		"remove": clear,
	}[mode]
	// Loaded by path: left to find Get-Item itself, PowerShell searches every
	// installed module on each call, 20 seconds or more on some machines.
	files := `Import-Module "$PSHOME\Modules\Microsoft.PowerShell.Management\Microsoft.PowerShell.Management.psd1"; `
	ps := filepath.Join(os.Getenv("SystemRoot"), `System32\WindowsPowerShell\v1.0\powershell.exe`)
	// The script creates dst's folder, so it cannot start in it. It travels in
	// the environment: the command line is limited to 1024 characters.
	return h.RunAs(ctx, a, os.Getenv("SystemRoot"), []string{"GHRM_SCRIPT=$ErrorActionPreference = 'Stop'; " + files + script}, ps,
		"-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-Command", "& ([scriptblock]::Create($env:GHRM_SCRIPT))")
}
