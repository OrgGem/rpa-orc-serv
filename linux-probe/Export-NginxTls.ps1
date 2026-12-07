#requires -Version 7
param([Parameter(Mandatory)][string]$ConfigDirectory)
$ErrorActionPreference = 'Stop'
$tls = Join-Path $ConfigDirectory 'tls'
$edge = Join-Path $ConfigDirectory 'nginx-tls'
$null = New-Item -ItemType Directory -Force -Path $edge
$password = [IO.File]::ReadAllText((Join-Path $tls 'pfx-password'))
$cert = [Security.Cryptography.X509Certificates.X509Certificate2]::new(
    (Join-Path $tls 'tls.pfx'), $password, [Security.Cryptography.X509Certificates.X509KeyStorageFlags]'EphemeralKeySet, Exportable')
try {
    $key = [Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey($cert)
    try {
        [IO.File]::WriteAllText((Join-Path $edge 'tls.key'), $key.ExportPkcs8PrivateKeyPem())
        [IO.File]::WriteAllText((Join-Path $edge 'tls.crt'), $cert.ExportCertificatePem())
        Copy-Item -LiteralPath (Join-Path $tls 'ca.pem') -Destination (Join-Path $edge 'ca.pem') -Force
    } finally {
        $key.Dispose()
    }
} finally {
    $cert.Dispose()
}
