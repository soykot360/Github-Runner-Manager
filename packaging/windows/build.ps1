param(
    [Parameter(Mandatory)][string]$Dist,
    [Parameter(Mandatory)][string]$MSYS2,
    [ValidateSet("amd64", "arm64")][string]$Arch = "amd64"
)
$ErrorActionPreference = 'Stop'
$Dist = (Resolve-Path -LiteralPath $Dist).Path
$target = if ($Arch -eq 'amd64') { 'ucrt64' } else { 'clangarm64' }
$native = Join-Path $MSYS2 $target
$prefix = if ($Arch -eq 'amd64') { 'mingw-w64-ucrt-x86_64' } else { 'mingw-w64-clang-aarch64' }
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
$objdump = if ($Arch -eq 'amd64') {
    Join-Path $native 'bin/objdump.exe'
} else {
    Join-Path $native 'bin/llvm-objdump.exe'
}
# MSYS2 has no ARM64 NSIS; the x64 one runs under emulation on Windows on ARM,
# and its x86 installer stub installs the ARM64 payload.
$nsis = Join-Path $MSYS2 'ucrt64'
$makensis = Join-Path $nsis 'bin/makensis.exe'
$nsisPackage = & $pacman -Q mingw-w64-ucrt-x86_64-nsis
if ($LASTEXITCODE -ne 0 -or $nsisPackage -notmatch '^mingw-w64-ucrt-x86_64-nsis 3\.[0-9]+(?:\.[0-9]+)?-[0-9]+$') {
    throw "Unexpected NSIS package: $nsisPackage"
}

$components = [ordered]@{}
$nativeLicenses = @{
    sqlcipher = 'BSD-3-Clause'
    openssl = 'Apache-2.0'
    libwinpthread = 'MIT'
}

function Copy-ImportedLibraries([string]$Binary, [string]$Payload) {
    $headers = & $objdump -p $Binary
    if ($LASTEXITCODE -ne 0) { throw "Could not read native imports of $Binary" }
    foreach ($line in $headers) {
        if ($line -notmatch '^\s+DLL Name:\s+([a-z0-9._-]+\.dll)\s*$') { continue }
        $dll = $Matches[1].ToLowerInvariant()
        if ($dll.StartsWith('api-ms-win-') -or $dll.StartsWith('ext-ms-win-')) { continue }
        if (Test-Path -LiteralPath (Join-Path "$env:SystemRoot/System32" $dll) -PathType Leaf) { continue }
        if ($components.Contains($dll)) { continue }

        $component = switch -regex ($dll) {
            '^libsqlcipher-[0-9]+\.dll$' { 'sqlcipher'; break }
            '^libcrypto-[0-9]+-(?:x64|arm64|aarch64)\.dll$' { 'openssl'; break }
            '^libwinpthread-1\.dll$' { 'libwinpthread'; break }
            default { throw "Review redistribution terms for unrecognized DLL $dll" }
        }
        $packageName = "$prefix-$component"
        $installedPackage = & $pacman -Q $packageName
        if ($LASTEXITCODE -ne 0 -or !$installedPackage.StartsWith("$packageName ")) {
            throw "Cannot identify package supplying $dll"
        }
        $packageVersion = $installedPackage.Substring($packageName.Length + 1)
        $source = Join-Path $native "bin/$dll"
        Copy-Item -LiteralPath $source -Destination $Payload
        Copy-Item -LiteralPath (Join-Path $native "share/licenses/$component") -Destination (Join-Path $Payload 'licenses') -Recurse
        $components[$dll] = @{
            type = 'library'
            name = $packageName
            version = $packageVersion
            purl = "pkg:generic/$packageName@$packageVersion"
            hashes = @(@{ alg = 'SHA-256'; content = (Get-FileHash -Algorithm SHA256 -LiteralPath $source).Hash.ToLowerInvariant() })
            licenses = @(@{ license = @{ id = $nativeLicenses[$component] } })
        }
        Copy-ImportedLibraries $source $Payload
    }
}

$scratch = Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid())
$payload = Join-Path $scratch 'GitHub Runner Manager'
$deletionScript = Join-Path $scratch 'delete-payload.nsh'
$sbomName = 'native-windows.cdx.json'
try {
    New-Item -ItemType Directory -Path (Join-Path $payload 'licenses') -Force | Out-Null
    Copy-Item -LiteralPath $cli,$desktop,(Join-Path $Dist 'third-party-notices.tar.gz') -Destination $payload
    Copy-Item -LiteralPath (Join-Path $repository 'LICENSE') -Destination $payload
    Copy-ImportedLibraries $cli $payload
    if (!$components.Keys.Where({ $_.StartsWith('libsqlcipher-') }).Count) { throw 'SQLCipher import was not bundled' }
    $cliArchive = Join-Path $Dist "ghrunner-cli_${version}_windows_${Arch}.zip"
    $cliFiles = Get-ChildItem -LiteralPath $payload | Where-Object Name -ne 'ghrunner-desktop.exe'
    Compress-Archive -LiteralPath $cliFiles.FullName -DestinationPath $cliArchive
    Copy-ImportedLibraries $desktop $payload
    @{
        bomFormat = 'CycloneDX'
        specVersion = '1.6'
        version = 1
        components = @($components.Values)
    } | ConvertTo-Json -Depth 9 | Set-Content -Encoding utf8 (Join-Path $payload $sbomName)
    Copy-Item -LiteralPath (Join-Path $payload $sbomName) -Destination $Dist
    Compress-Archive -LiteralPath $payload -DestinationPath (Join-Path $Dist "ghrunner-portable_${version}_windows_${Arch}.zip")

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
