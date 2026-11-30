param(
    [Parameter(Mandatory)][string]$Dist,
    [Parameter(Mandatory)][string]$MSYS2
)
$ErrorActionPreference = 'Stop'
$Dist = (Resolve-Path -LiteralPath $Dist).Path
$UCRT = Join-Path $MSYS2 ucrt64
$repository = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$cli = Join-Path $Dist ghrunner.exe
$desktop = Join-Path $Dist ghrunner-desktop.exe
$version = & $cli version
if ($LASTEXITCODE -ne 0 -or $version -notmatch '^([0-9]+\.[0-9]+\.[0-9]+)-dev\.([0-9]+)$') {
    throw 'Expected a development preview version from the CLI'
}
$numericVersion = "$($Matches[1]).$($Matches[2])"
$desktopVersion = & $desktop --version
if ($LASTEXITCODE -ne 0 -or $desktopVersion -ne $version) { throw 'Desktop and CLI versions differ' }

$pacman = Join-Path $MSYS2 'usr/bin/pacman.exe'
$makensis = Join-Path $UCRT 'bin/makensis.exe'
$objdump = Join-Path $UCRT 'bin/objdump.exe'
$nsisPackage = & $pacman -Q mingw-w64-ucrt-x86_64-nsis
if ($LASTEXITCODE -ne 0 -or $nsisPackage -ne 'mingw-w64-ucrt-x86_64-nsis 3.13-2') {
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
            '^libcrypto-[0-9]+-x64\.dll$' { 'openssl'; break }
            '^libwinpthread-1\.dll$' { 'libwinpthread'; break }
            default { throw "Review redistribution terms for unrecognized DLL $dll" }
        }
        $packageName = "mingw-w64-ucrt-x86_64-$component"
        $installedPackage = & $pacman -Q $packageName
        if ($LASTEXITCODE -ne 0 -or !$installedPackage.StartsWith("$packageName ")) {
            throw "Cannot identify package supplying $dll"
        }
        $packageVersion = $installedPackage.Substring($packageName.Length + 1)
        $source = Join-Path $UCRT "bin/$dll"
        Copy-Item -LiteralPath $source -Destination $Payload
        Copy-Item -LiteralPath (Join-Path $UCRT "share/licenses/$component") -Destination (Join-Path $Payload 'licenses') -Recurse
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
    Copy-Item -LiteralPath (Join-Path $UCRT 'share/licenses/nsis') -Destination (Join-Path $payload 'licenses') -Recurse
    Copy-ImportedLibraries $cli $payload
    Copy-ImportedLibraries $desktop $payload
    if (!$components.Keys.Where({ $_.StartsWith('libsqlcipher-') }).Count) { throw 'SQLCipher import was not bundled' }
    @{
        bomFormat = 'CycloneDX'
        specVersion = '1.6'
        version = 1
        components = @($components.Values)
    } | ConvertTo-Json -Depth 9 | Set-Content -Encoding utf8 (Join-Path $payload $sbomName)
    Copy-Item -LiteralPath (Join-Path $payload $sbomName) -Destination $Dist
    Compress-Archive -LiteralPath $payload -DestinationPath (Join-Path $Dist "ghrunner-portable_${version}_windows_amd64.zip")

    $deletions = foreach ($file in (Get-ChildItem -LiteralPath $payload -Recurse -File)) {
        $relative = [IO.Path]::GetRelativePath($payload, $file.FullName)
        if ($relative -notmatch '^[a-zA-Z0-9_. \\-]+$') { throw "Unsupported payload file name: $relative" }
        'Delete "$INSTDIR\' + $relative + '"'
    }
    $deletions += Get-ChildItem -LiteralPath $payload -Recurse -Directory |
        Sort-Object { $_.FullName.Length } -Descending |
        ForEach-Object { 'RMDir "$INSTDIR\' + [IO.Path]::GetRelativePath($payload, $_.FullName) + '"' }
    $deletions | Set-Content -Encoding utf8 $deletionScript
    $installer = Join-Path $Dist "ghrunner-desktop_${version}_windows_amd64.exe"
    & $makensis /V2 /WX "/DOUTPUT=$installer" "/DNUMERIC_VERSION=$numericVersion" "/DVERSION=$version" `
        "/DLICENSE=$(Join-Path $repository 'LICENSE')" "/DPAYLOAD=$payload" "/DDELETE_PAYLOAD=$deletionScript" `
        (Join-Path $PSScriptRoot 'installer.nsi')
    if ($LASTEXITCODE -ne 0 -or !(Test-Path -LiteralPath $installer)) { throw 'NSIS package build failed' }
} finally {
    if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
}
