param(
    [Parameter(Mandatory)][string]$Dist,
    [Parameter(Mandatory)][string]$Version,
    [ValidateSet("amd64", "arm64")][string]$Arch = "amd64"
)
$ErrorActionPreference = 'Stop'
$installer = Join-Path $Dist "ghrunner-desktop_${Version}_windows_${Arch}.exe"
$archive = Join-Path $Dist "ghrunner-portable_${Version}_windows_${Arch}.zip"
$installed = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Programs/GitHub Runner Manager'
$registry = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\GitHubRunnerManager'
$scratch = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
$savedPath = $env:PATH
$savedLocalAppData = $env:LOCALAPPDATA

# Windows can hold a program's file for a moment after it ended.
function Remove-Scratch {
    for ($try = 1; $try -lt 20 -and (Test-Path -LiteralPath $scratch); $try++) {
        Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $scratch) { Start-Sleep -Milliseconds 500 }
    }
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}

function Check-Programs([string]$Directory) {
    $cli = Join-Path $Directory ghrunner.exe
    $desktop = Join-Path $Directory ghrunner-desktop.exe
    $cliVersion = & $cli version
    if ($LASTEXITCODE -ne 0 -or $cliVersion -ne $Version) { throw 'Unexpected CLI version' }
    # PowerShell waits for a windowed program only when its output is piped.
    $desktopVersion = (& $desktop --version | Out-String).Trim()
    if ($LASTEXITCODE -ne 0 -or $desktopVersion -ne $Version) { throw 'Unexpected Desktop version' }
}

function Invoke-Silent([string]$Executable) {
    $process = Start-Process -FilePath $Executable -ArgumentList '/S' -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "$Executable failed with exit code $($process.ExitCode)" }
}

# The WebView2 processes of the app: of one type, or its browser process.
function Get-PageProcess([int]$App, [string]$Type) {
    $all = @(Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'")
    $browser = @($all | Where-Object { $_.ParentProcessId -eq $App })
    if (!$Type) { return $browser }
    @($all | Where-Object { $_.ParentProcessId -in $browser.ProcessId -and $_.CommandLine -match "--type=$Type\b" })
}

# A page that crashed must come back: else the window stays blank.
function Test-PageRecovery([int]$App, [string]$Type) {
    $name = $Type ? $Type : 'browser'
    $before = @(Get-PageProcess $App $Type | ForEach-Object { $_.ProcessId })
    if (!$before) { throw "The Desktop has no $name process" }
    $old = $before + @(Get-PageProcess $App 'renderer' | ForEach-Object { $_.ProcessId })
    $before | ForEach-Object { Stop-Process -Id $_ -Force -ErrorAction SilentlyContinue }
    $deadline = [DateTime]::UtcNow.AddSeconds(30)
    do {
        Start-Sleep -Milliseconds 500
        $now = @(Get-PageProcess $App 'renderer' | Where-Object { $_.ProcessId -notin $old })
    } while (!$now -and [DateTime]::UtcNow -lt $deadline)
    if (!$now) { throw "The Desktop did not open its page again after its $name process ended" }
    Write-Host "The page is back after its $name process ended"
}

function Test-DesktopWindow([string]$Directory) {
    $desktop = Start-Process -FilePath (Join-Path $Directory ghrunner-desktop.exe) -PassThru
    try {
        $deadline = [DateTime]::UtcNow.AddSeconds(30)
        do {
            Start-Sleep -Milliseconds 250
            $desktop.Refresh()
        } while (!$desktop.HasExited -and $desktop.MainWindowTitle -ne 'GitHub Runner Manager' -and [DateTime]::UtcNow -lt $deadline)
        if ($desktop.HasExited -or $desktop.MainWindowTitle -ne 'GitHub Runner Manager') {
            throw 'Installed Desktop window did not open'
        }
        # Closing the window keeps the app in the notification area; opening it again shows the same one.
        # A console window left beside it would show up here too.
        for ($try = 1; $try -le 6 -and !$desktop.HasExited -and $desktop.MainWindowTitle; $try++) {
            Write-Host "Close $try of window $($desktop.MainWindowHandle) '$($desktop.MainWindowTitle)': $($desktop.CloseMainWindow())"
            Start-Sleep -Seconds 4
            $desktop.Refresh()
        }
        if ($desktop.HasExited) { throw 'Closing the window ended the Desktop' }
        if ($desktop.MainWindowTitle) { throw "Closing the window left '$($desktop.MainWindowTitle)' open" }
        # The invisible window that brings the app its events must outlive a request to close, as taskkill sends it.
        if ($desktop.MainWindowHandle -ne 0) { $null = $desktop.CloseMainWindow() }
        $second = Start-Process -FilePath (Join-Path $Directory ghrunner-desktop.exe) -PassThru
        if (!$second.WaitForExit(15000)) {
            $second.Kill()
            throw 'A second Desktop kept running'
        }
        $deadline = [DateTime]::UtcNow.AddSeconds(15)
        do {
            Start-Sleep -Milliseconds 250
            $desktop.Refresh()
        } while (!$desktop.HasExited -and $desktop.MainWindowTitle -ne 'GitHub Runner Manager' -and [DateTime]::UtcNow -lt $deadline)
        if ($desktop.HasExited -or $desktop.MainWindowTitle -ne 'GitHub Runner Manager') { throw 'Opening the Desktop again did not show its window' }
        Test-PageRecovery $desktop.Id 'renderer'
        Start-Sleep -Seconds 3
        Test-PageRecovery $desktop.Id ''
    } finally {
        if (!$desktop.HasExited) {
            $desktop.Kill()
            $desktop.WaitForExit()
        }
    }

}

function Test-Database {
    $result = & (Join-Path $installed ghrunner.exe) database check | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $result.integrity -ne 'ok') { throw 'Installed CLI database check failed' }
}

$cliArchive = Join-Path $Dist "ghrunner-cli_${Version}_windows_${Arch}.zip"
$portableTest = Join-Path $scratch 'portable'
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $env:LOCALAPPDATA = Join-Path $scratch 'portable-state'
    Expand-Archive -LiteralPath $cliArchive -DestinationPath (Join-Path $scratch 'cli')
    $cli = Join-Path $scratch 'cli/ghrunner.exe'
    if ((& $cli version) -ne $Version -or $LASTEXITCODE -ne 0) { throw 'Unexpected portable CLI version' }
    $checked = & $cli database check | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $checked.integrity -ne 'ok') { throw 'Portable CLI database check failed' }
    Expand-Archive -LiteralPath $archive -DestinationPath $portableTest
    $portableApp = Join-Path $portableTest 'GitHub Runner Manager'
    Check-Programs $portableApp
    if ($Arch -eq 'arm64') { Test-DesktopWindow $portableApp }
} finally {
    $env:PATH = $savedPath
    $env:LOCALAPPDATA = $savedLocalAppData
    Remove-Scratch
}
if (!(Test-Path -LiteralPath $installer -PathType Leaf) -or !(Test-Path -LiteralPath $archive -PathType Leaf)) {
    throw 'Expected Windows preview installer and archive'
}
if ((Test-Path -LiteralPath $installed) -or (Test-Path -LiteralPath $registry)) {
    throw 'Run package tests on a disposable Windows host without an existing installation'
}
New-Item -ItemType Directory -Path $scratch | Out-Null
try {
    $env:PATH = "$env:SystemRoot\System32;$env:SystemRoot"
    $env:LOCALAPPDATA = Join-Path $scratch 'state'
    Expand-Archive -LiteralPath $archive -DestinationPath $scratch
    Check-Programs (Join-Path $scratch 'GitHub Runner Manager')
    Invoke-Silent $installer
    Check-Programs $installed
    if ((Get-ItemProperty -LiteralPath $registry).DisplayVersion -ne $Version) { throw 'Unexpected installed version' }
    Test-Database

    Test-DesktopWindow $installed

    Invoke-Silent $installer
    Test-Database
    $keep = Join-Path $installed 'user-file.txt'
    Set-Content -LiteralPath $keep -Value 'keep'
    Invoke-Silent (Join-Path $installed uninstall.exe)
    if ((Test-Path -LiteralPath (Join-Path $installed ghrunner-desktop.exe)) -or
        (Test-Path -LiteralPath (Join-Path $installed ghrunner.exe)) -or
        (Test-Path -LiteralPath $registry) -or !(Test-Path -LiteralPath $keep)) {
        throw 'Uninstall failed to preserve only user-owned contents'
    }
} finally {
    $env:PATH = $savedPath
    $env:LOCALAPPDATA = $savedLocalAppData
    $uninstaller = Join-Path $installed uninstall.exe
    if (Test-Path -LiteralPath $uninstaller) { Invoke-Silent $uninstaller }
    $keep = Join-Path $installed 'user-file.txt'
    if (Test-Path -LiteralPath $keep) { Remove-Item -LiteralPath $keep }
    if ((Test-Path -LiteralPath $installed) -and !(Get-ChildItem -Force -LiteralPath $installed)) {
        Remove-Item -LiteralPath $installed
    }
    Remove-Scratch
}
