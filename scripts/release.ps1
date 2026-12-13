param(
    [Parameter(Mandatory)]
    [ValidatePattern('^\d+\.\d+\.\d+$')]
    [string]$Version,

    [Parameter(Mandatory)]
    [ValidatePattern('^[A-Za-z0-9-]+/[A-Za-z0-9_.-]+$')]
    [string]$Repository,

    [switch]$Publish
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$key = Join-Path $env:LOCALAPPDATA 'AirMeshReleaseSigning/airmesh.key'
$signingKey = $env:TAURI_SIGNING_PRIVATE_KEY
$publicKey = $env:AIRMESH_UPDATER_PUBLIC_KEY
if (!$signingKey -and !$publicKey) {
    if (!(Test-Path -LiteralPath $key) -or !(Test-Path -LiteralPath "$key.pub")) {
        throw 'Generate the Airpeer signing key pair before packaging a release. See README.md.'
    }
    $signingKey = $key
    $publicKey = Get-Content -Raw -LiteralPath "$key.pub"
}
if (!$signingKey -or !$publicKey) {
    throw 'Set both the private signing key and its matching updater public key.'
}

$tag = "v$Version"
$installer = "Airpeer_${Version}_x64-setup.exe"
$overlay = @{
    version = $Version
    bundle = @{ createUpdaterArtifacts = $true }
    plugins = @{
        updater = @{
            pubkey = $publicKey.Trim()
            requireSignedVersion = $true
            endpoints = @("https://github.com/$Repository/releases/latest/download/latest.json")
            windows = @{ installMode = 'passive' }
        }
    }
}

if ($Publish) {
    $null = Get-Command gh
    $draft = & gh release view $tag --repo $Repository --json isDraft --jq .isDraft 2>$null
    if ($LASTEXITCODE -eq 0 -and $draft -ne 'true') {
        throw "Release $tag is already published. Choose a higher version."
    }
}

$previousKey = $env:TAURI_SIGNING_PRIVATE_KEY
$configFile = New-TemporaryFile
Push-Location $root
try {
    $env:TAURI_SIGNING_PRIVATE_KEY = $signingKey
    $overlay | ConvertTo-Json -Depth 6 | Set-Content -Encoding utf8 -LiteralPath $configFile.FullName
    # Tauri selects its config reader by extension.
    $configPath = "$($configFile.FullName).json"
    Move-Item -LiteralPath $configFile.FullName -Destination $configPath
    if ((rustc -vV) -notcontains 'host: x86_64-pc-windows-msvc') {
        throw 'The release publisher requires the x64 Windows MSVC Rust toolchain.'
    }
    bun run tauri build --ci --bundles nsis --config $configPath -- --locked
    if ($LASTEXITCODE -ne 0) { throw 'Airpeer build or updater signing failed.' }

    $bundle = Join-Path $root 'src-tauri/target/release/bundle/nsis'
    $signature = (Get-Content -Raw -LiteralPath (Join-Path $bundle "$installer.sig")).Trim()
    if ([string]::IsNullOrWhiteSpace($signature)) { throw 'No updater signature was generated.' }
    $output = Join-Path $root "releases/$Version"
    New-Item -ItemType Directory -Force $output | Out-Null
    Copy-Item -LiteralPath (Join-Path $bundle $installer) -Destination $output
    $manifest = Join-Path $output 'latest.json'
    $feed = @{
        version = $Version
        platforms = @{
            'windows-x86_64' = @{
                signature = $signature
                url = "https://github.com/$Repository/releases/download/$tag/$installer"
            }
        }
    }
    # Windows-only releases keep pointing Android clients at the last packaged APK.
    $androidVersion = (Get-Content -Raw (Join-Path $root 'src-tauri/tauri.android.conf.json') | ConvertFrom-Json).version
    $apkName = "Airpeer-Android-arm64-$androidVersion.apk"
    $android = Join-Path $root "product-web-p2p-showcase/public/downloads/$apkName"
    $feed.android = @{
        version = $androidVersion
        sha256 = (Get-FileHash -LiteralPath $android -Algorithm SHA256).Hash.ToLowerInvariant()
        url = "https://github.com/$Repository/releases/download/v$androidVersion/$apkName"
    }
    $feed | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 -LiteralPath $manifest
    if ($Publish) {
        if ($draft -ne 'true') {
            $target = @()
            if ($env:GITHUB_SHA) { $target = @('--target', $env:GITHUB_SHA) }
            & gh release create $tag --repo $Repository --title "Airpeer $Version" --notes "Airpeer $Version" --draft @target
            if ($LASTEXITCODE -ne 0) { throw 'GitHub could not create the release draft.' }
        }
        & gh release upload $tag (Join-Path $output $installer) --repo $Repository --clobber
        if ($LASTEXITCODE -ne 0) { throw 'GitHub could not upload the installer.' }
        & gh release upload $tag $manifest --repo $Repository --clobber
        if ($LASTEXITCODE -ne 0) { throw 'GitHub could not upload the update manifest.' }
        if ($androidVersion -eq $Version) {
            & gh release upload $tag $android --repo $Repository --clobber
            if ($LASTEXITCODE -ne 0) { throw 'GitHub could not upload the matching Android APK.' }
        }
        $notes = @()
        $notesPath = Join-Path $root "docs/release-notes/$Version.md"
        if (Test-Path -LiteralPath $notesPath) { $notes = @('--notes-file', $notesPath) }
        & gh release edit $tag --repo $Repository --draft=false --latest @notes
        if ($LASTEXITCODE -ne 0) { throw 'GitHub could not publish the release draft.' }
    }
    Copy-Item -LiteralPath (Join-Path $bundle "$installer.sig") -Destination $output
    Write-Output "Signed installer: $output"
} finally {
    $env:TAURI_SIGNING_PRIVATE_KEY = $previousKey
    Pop-Location
    if ($configPath -and (Test-Path -LiteralPath $configPath)) {
        Remove-Item -LiteralPath $configPath
    } elseif (Test-Path -LiteralPath $configFile.FullName) {
        Remove-Item -LiteralPath $configFile.FullName
    }
}
