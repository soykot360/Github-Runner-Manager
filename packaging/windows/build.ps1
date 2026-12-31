param(
    [Parameter(Mandatory)][string]$Dist,
    [Parameter(Mandatory)][string]$MSYS2,
    [ValidateSet("amd64", "arm64")][string]$Arch = "amd64"
)
$ErrorActionPreference = 'Stop'
$Dist = (Resolve-Path -LiteralPath $Dist).Path
$repository = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$cli = Join-Path $Dist ghrunner.exe
$desktop = Join-Path $Dist ghrunner-desktop.exe
$version = & $cli version
if ($LASTEXITCODE -ne 0 -or $version -notmatch '^([0-9]+\.[0-9]+\.[0-9]+)(?:-(?:dev|alpha|beta|rc)\.[1-9][0-9]*)?$') {
    throw 'Expected a valid version from the CLI'
}
$buildNumber = if ($env:GITHUB_RUN_NUMBER) { [int]$env:GITHUB_RUN_NUMBER } else { 1 }
$numericVersion = "$($Matches[1]).$buildNumber"
# PowerShell waits for a windowed program only when its output is piped.
$desktopVersion = (& $desktop --version | Out-String).Trim()
if ($LASTEXITCODE -ne 0 -or $desktopVersion -ne $version) { throw 'Desktop and CLI versions differ' }

$pacman = Join-Path $MSYS2 'usr/bin/pacman.exe'
# MSYS2 has no ARM64 NSIS; the x64 one runs under emulation on Windows on ARM,
# and its x86 installer stub installs the ARM64 payload.
$nsis = Join-Path $MSYS2 'ucrt64'
$makensis = Join-Path $nsis 'bin/makensis.exe'
$nsisPackage = & $pacman -Q mingw-w64-ucrt-x86_64-nsis
if ($LASTEXITCODE -ne 0 -or $nsisPackage -notmatch '^mingw-w64-ucrt-x86_64-nsis 3\.[0-9]+(?:\.[0-9]+)?-[0-9]+$') {
    throw "Unexpected NSIS package: $nsisPackage"
}

$scratch = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
$payload = Join-Path $scratch 'GitHub Runner Manager'
$deletionScript = Join-Path $scratch 'delete-payload.nsh'
try {
    New-Item -ItemType Directory -Path $payload -Force | Out-Null
    Copy-Item -LiteralPath $cli,$desktop,(Join-Path $Dist 'third-party-notices.tar.gz') -Destination $payload
    Copy-Item -LiteralPath (Join-Path $repository 'LICENSE') -Destination $payload
    $cliArchive = Join-Path $Dist "ghrunner-cli_${version}_windows_${Arch}.zip"
    $cliFiles = Get-ChildItem -LiteralPath $payload | Where-Object Name -ne 'ghrunner-desktop.exe'
    Compress-Archive -LiteralPath $cliFiles.FullName -DestinationPath $cliArchive
    Compress-Archive -LiteralPath $payload -DestinationPath (Join-Path $Dist "ghrunner-portable_${version}_windows_${Arch}.zip")

    New-Item -ItemType Directory -Path (Join-Path $payload 'licenses') | Out-Null
    Copy-Item -LiteralPath (Join-Path $nsis 'share/licenses/nsis') -Destination (Join-Path $payload 'licenses') -Recurse
    $deletions = foreach ($file in (Get-ChildItem -LiteralPath $payload -Recurse -File)) {
        $relative = [IO.Path]::GetRelativePath($payload, $file.FullName)
        if ($relative -notmatch '^[a-zA-Z0-9_. \\-]+$') { throw "Unsupported payload file name: $relative" }
        'Delete "$INSTDIR\' + $relative + '"'
    }
    $deletions += Get-ChildItem -LiteralPath $payload -Recurse -Directory |
        Sort-Object { $_.FullName.Length } -Descending |
        ForEach-Object { 'RMDir "$INSTDIR\' + [IO.Path]::GetRelativePath($payload, $_.FullName) + '"' }
    $deletions | Set-Content -Encoding utf8 $deletionScript
    $installer = Join-Path $Dist "ghrunner-desktop_${version}_windows_${Arch}.exe"
    & $makensis /V2 /WX "/DOUTPUT=$installer" "/DNUMERIC_VERSION=$numericVersion" "/DVERSION=$version" `
        "/DICON=$(Join-Path $repository 'desktop/branding/icon.ico')" "/DLICENSE=$(Join-Path $repository 'LICENSE')" "/DPAYLOAD=$payload" "/DDELETE_PAYLOAD=$deletionScript" `
        (Join-Path $PSScriptRoot 'installer.nsi')
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $installer)) { throw 'NSIS package build failed' }
} finally {
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
