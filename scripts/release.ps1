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
        throw 'Generate the AirMesh signing key pair before packaging a release. See README.md.'
    }
    $signingKey = $key
    $publicKey = Get-Content -Raw -LiteralPath "$key.pub"
}
if (!$signingKey -or !$publicKey) {
    throw 'Set both the private signing key and its matching updater public key.'
}

$tag = "v$Version"
$installer = "AirMesh_${Version}_x64-setup.exe"
$overlay = @{
    version = $Version
    bundle = @{ createUpdaterArtifacts = $true }
    plugins = @{
        updater = @{
            pubkey = $publicKey.Trim()
            windows = @{ installMode = 'passive' }
        }
        airmeshUpdates = @{ repository = $Repository }
    }
}

if ($Publish) {
    $null = Get-Command gh
    $visibility = & gh repo view $Repository --json visibility --jq .visibility
    if ($LASTEXITCODE -ne 0 -or $visibility -ne 'PRIVATE') {
        throw 'The private update repository must exist and GitHub CLI must have access.'
    }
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
    npm run tauri -- build --ci --bundles nsis --config $configPath
    if ($LASTEXITCODE -ne 0) { throw 'AirMesh build or updater signing failed.' }

    $bundle = Join-Path $root 'src-tauri/target/release/bundle/nsis'
    $signature = (Get-Content -Raw -LiteralPath (Join-Path $bundle "$installer.sig")).Trim()
    if ([string]::IsNullOrWhiteSpace($signature)) { throw 'No updater signature was generated.' }
    $output = Join-Path $root "releases/$Version"
    New-Item -ItemType Directory -Force $output | Out-Null
    Copy-Item -LiteralPath (Join-Path $bundle $installer) -Destination $output
    if ($Publish) {
        if ($draft -ne 'true') {
            $target = @()
            if ($env:GITHUB_SHA) { $target = @('--target', $env:GITHUB_SHA) }
            & gh release create $tag --repo $Repository --title "AirMesh $Version" --notes "AirMesh $Version" --draft @target
            if ($LASTEXITCODE -ne 0) { throw 'GitHub could not create the release draft.' }
        }
        & gh release upload $tag (Join-Path $output $installer) --repo $Repository --clobber
        if ($LASTEXITCODE -ne 0) { throw 'GitHub could not upload the installer.' }
        $asset = & gh api --paginate "repos/$Repository/releases" --jq ".[] | select(.draft and .tag_name == `"$tag`") | .assets[] | select(.name == `"$installer`") | .id"
        if ($LASTEXITCODE -ne 0 -or $asset -notmatch '^\d+$') { throw 'GitHub did not return the installer asset ID.' }

        $manifest = Join-Path $output 'latest.json'
        @{
            version = $Version
            platforms = @{
                'windows-x86_64' = @{
                    signature = $signature
                    url = "https://api.github.com/repos/$Repository/releases/assets/$asset"
                }
            }
        } | ConvertTo-Json -Depth 5 | Set-Content -Encoding utf8 -LiteralPath $manifest
        & gh release upload $tag $manifest --repo $Repository --clobber
        if ($LASTEXITCODE -ne 0) { throw 'GitHub could not upload the update manifest.' }
        & gh release edit $tag --repo $Repository --draft=false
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
