param(
    [Parameter(Mandatory = $true)]
    [string[]]$Paths,
    [string]$TimestampUrl = "http://timestamp.digicert.com",
    [switch]$AllowUntrusted
)

$ErrorActionPreference = 'Stop'

function Find-SignTool {
    $onPath = Get-Command signtool.exe -ErrorAction SilentlyContinue
    if ($onPath) {
        return $onPath.Source
    }
    $roots = @(
        (Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'),
        (Join-Path $env:ProgramFiles 'Windows Kits\10\bin')
    )
    foreach ($root in $roots) {
        if (-not (Test-Path $root)) {
            continue
        }
        $candidate = Get-ChildItem -Path $root -Recurse -Filter signtool.exe -ErrorAction SilentlyContinue |
            Where-Object { $_.FullName -match '\\x64\\' } |
            Sort-Object FullName -Descending |
            Select-Object -First 1
        if ($candidate) {
            return $candidate.FullName
        }
    }
    throw 'signtool.exe was not found in PATH or the Windows SDK'
}

$certificateBase64 = $env:ETDX_WINDOWS_CERTIFICATE_BASE64
$certificatePassword = $env:ETDX_WINDOWS_CERTIFICATE_PASSWORD
$expectedThumbprint = $env:ETDX_WINDOWS_CERT_THUMBPRINT
$required = $env:ETDX_REQUIRE_WINDOWS_SIGNING -eq 'true'
if (-not [string]::IsNullOrWhiteSpace($env:ETDX_WINDOWS_TIMESTAMP_URL)) {
    $TimestampUrl = $env:ETDX_WINDOWS_TIMESTAMP_URL
}

if ([string]::IsNullOrWhiteSpace($certificateBase64)) {
    if ($required) {
        throw 'ETDX_WINDOWS_CERTIFICATE_BASE64 is required for signed Windows releases'
    }
    foreach ($path in $Paths) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "missing file to sign: $path"
        }
        Write-Output "UNSIGNED $path (Windows signing secrets are not configured)"
    }
    return
}

$signTool = Find-SignTool
$pfxPath = Join-Path ([IO.Path]::GetTempPath()) ("etdx-signing-{0}.pfx" -f [guid]::NewGuid().ToString('N'))
try {
    [IO.File]::WriteAllBytes($pfxPath, [Convert]::FromBase64String($certificateBase64))
    foreach ($path in $Paths) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "missing file to sign: $path"
        }
        $arguments = @('sign', '/fd', 'SHA256', '/f', $pfxPath)
        if (-not [string]::IsNullOrEmpty($certificatePassword)) {
            $arguments += @('/p', $certificatePassword)
        }
        if (-not [string]::IsNullOrWhiteSpace($TimestampUrl)) {
            $arguments += @('/tr', $TimestampUrl, '/td', 'SHA256')
        }
        $arguments += $path
        & $signTool @arguments
        if ($LASTEXITCODE -ne 0) {
            throw "signtool sign failed for $path (exit $LASTEXITCODE)"
        }

        $signature = Get-AuthenticodeSignature -FilePath $path
        if (-not $signature.SignerCertificate) {
            throw "no Authenticode signer found on $path"
        }
        if ($AllowUntrusted) {
            if ($signature.Status -in @('NotSigned', 'HashMismatch')) {
                throw "invalid Authenticode signature on ${path}: $($signature.Status) $($signature.StatusMessage)"
            }
        } elseif ($signature.Status -ne 'Valid') {
            throw "Authenticode signature on ${path} is not valid: $($signature.Status) $($signature.StatusMessage)"
        }
        if (-not [string]::IsNullOrWhiteSpace($expectedThumbprint)) {
            $expected = $expectedThumbprint.Replace(' ', '').ToUpperInvariant()
            $actual = $signature.SignerCertificate.Thumbprint.Replace(' ', '').ToUpperInvariant()
            if ($actual -ne $expected) {
                throw "signer thumbprint mismatch for ${path}: got $actual, expected $expected"
            }
        }
        $hash = (Get-FileHash -Path $path -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Output ("SIGNED {0} status={1} signer={2} sha256={3}" -f (Split-Path $path -Leaf), $signature.Status, $signature.SignerCertificate.Subject, $hash)
    }
}
finally {
    if (Test-Path -LiteralPath $pfxPath) {
        Remove-Item -LiteralPath $pfxPath -Force
    }
}
