param(
    [Parameter(Mandatory = $true)]
    [string]$ExePath
)

$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $ExePath).Path
$cargo = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'Cargo.toml') -Raw
$version = [regex]::Match($cargo, '(?m)^version\s*=\s*"([0-9.]+)"').Groups[1].Value
if (-not $version) { throw 'Cargo.toml version could not be read.' }

$sdkVersion = '1.0.3800.47'
$url = "https://api.nuget.org/v3-flatcontainer/microsoft.web.webview2/$sdkVersion/microsoft.web.webview2.$sdkVersion.nupkg"
$dist = Join-Path $PSScriptRoot 'dist'
$stage = Join-Path ([IO.Path]::GetTempPath()) ("OyunSaat-" + [Guid]::NewGuid().ToString('N'))

try {
    New-Item -ItemType Directory -Path $stage | Out-Null
    $download = Join-Path $stage 'Microsoft.Web.WebView2.zip'
    $extract = Join-Path $stage 'sdk'
    Invoke-WebRequest -Uri $url -OutFile $download -UseBasicParsing -TimeoutSec 90
    Expand-Archive -LiteralPath $download -DestinationPath $extract

    $loader = Join-Path $extract 'runtimes\win-x64\native\WebView2Loader.dll'
    $signature = Get-AuthenticodeSignature -LiteralPath $loader
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch 'Microsoft Corporation') {
        throw "Microsoft WebView2 loader signature could not be verified ($($signature.Status))."
    }

    $portable = Join-Path $stage 'OyunSaat'
    New-Item -ItemType Directory -Path $portable | Out-Null
    Copy-Item -LiteralPath $exe -Destination (Join-Path $portable 'OyunSaat.exe')
    Copy-Item -LiteralPath $loader -Destination $portable
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'LICENSE') -Destination (Join-Path $portable 'LICENSE.txt')
    foreach ($name in 'NOTICE.txt', 'THIRD-PARTY-LICENSES.txt') {
        Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $portable
    }
    New-Item -ItemType Directory -Path $dist -Force | Out-Null
    $zip = Join-Path $dist "OyunSaat-$version-windows-x64.zip"
    Compress-Archive -Path (Join-Path $portable '*') -DestinationPath $zip -Force
    Write-Output "Windows package: $zip"
} finally {
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
}
