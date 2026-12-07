#requires -Version 7
param(
    [string]$LabDirectory = (Join-Path $env:LOCALAPPDATA 'UiPathLinuxLab\23.4'),
    [switch]$RenewCertificate
)
$ErrorActionPreference = 'Stop'
$config = Join-Path $LabDirectory 'config'
$tls = Join-Path $config 'tls'
$null = New-Item -ItemType Directory -Path $tls -Force

function Read-LabPassword([string]$Name) {
    (Import-Clixml -LiteralPath (Join-Path $LabDirectory "$Name.credential.xml")).GetNetworkCredential().Password
}
function Save-Json($Object, [string]$Name) {
    $Object | ConvertTo-Json -Depth 15 | Set-Content -LiteralPath (Join-Path $config $Name) -Encoding utf8NoBOM
}
$seed = Get-Content -LiteralPath (Join-Path $LabDirectory 'identity-seed.json') -Raw | ConvertFrom-Json
$pfxPath = Join-Path $tls 'tls.pfx'
if ($RenewCertificate -or !(Test-Path -LiteralPath $pfxPath)) {
    $rootKey = [Security.Cryptography.RSA]::Create(3072)
    $serverKey = [Security.Cryptography.RSA]::Create(2048)
    $hash = [Security.Cryptography.HashAlgorithmName]::SHA256
    $padding = [Security.Cryptography.RSASignaturePadding]::Pkcs1
    $ca = [Security.Cryptography.X509Certificates.CertificateRequest]::new('CN=UiPath Local Lab CA',$rootKey,$hash,$padding)
    $ca.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509BasicConstraintsExtension]::new($true,$false,0,$true))
    $ca.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509SubjectKeyIdentifierExtension]::new($ca.PublicKey,$false))
    $ca.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509KeyUsageExtension]::new('KeyCertSign, CrlSign',$true))
    $start = [DateTimeOffset]::UtcNow.AddMinutes(-10)
    $rootCert = $ca.CreateSelfSigned($start,$start.AddYears(2))
    $leaf = [Security.Cryptography.X509Certificates.CertificateRequest]::new('CN=localhost',$serverKey,$hash,$padding)
    $san = [Security.Cryptography.X509Certificates.SubjectAlternativeNameBuilder]::new()
    $san.AddDnsName('localhost')
    $san.AddIpAddress([Net.IPAddress]::Loopback)
    $leaf.CertificateExtensions.Add($san.Build())
    $leaf.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509SubjectKeyIdentifierExtension]::new($leaf.PublicKey,$false))
    $leaf.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509AuthorityKeyIdentifierExtension]::CreateFromCertificate($rootCert,$true,$false))
    $leaf.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509KeyUsageExtension]::new('DigitalSignature, KeyEncipherment',$true))
    $leaf.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509BasicConstraintsExtension]::new($false,$false,0,$true))
    $issued = $leaf.Create($rootCert,$start,$start.AddYears(1),[Security.Cryptography.RandomNumberGenerator]::GetBytes(16))
    $server = [Security.Cryptography.X509Certificates.RSACertificateExtensions]::CopyWithPrivateKey($issued,$serverKey)
    $newPassword = [Convert]::ToHexString([Security.Cryptography.RandomNumberGenerator]::GetBytes(32))
    [IO.File]::WriteAllBytes($pfxPath,$server.Export('Pfx',$newPassword))
    [IO.File]::WriteAllText((Join-Path $tls 'ca.pem'),$rootCert.ExportCertificatePem())
    [IO.File]::WriteAllText((Join-Path $tls 'pfx-password'),$newPassword)
    $server.Dispose()
    $issued.Dispose()
    $rootCert.Dispose()
    $rootKey.Dispose()
    $serverKey.Dispose()
}
& (Join-Path $PSScriptRoot 'Export-NginxTls.ps1') -ConfigDirectory $config
$dbPassword = Read-LabPassword database
$cs = "Server=tcp:mssql,1433;Initial Catalog=UiPathLinuxLab_234;User ID=UiPathLinuxLab_234_app;Password=$dbPassword;Encrypt=True;TrustServerCertificate=True;"
$identityUrl = 'https://localhost:18444/identity'
$orchUrl = 'https://localhost:18443'
$xml = [xml](Get-Content -LiteralPath (Join-Path $PSScriptRoot 'fixtures/orchestrator/UiPath.Orchestrator.dll.config') -Raw)
$defaultConnection = $xml.SelectSingleNode("/configuration/connectionStrings/add[@name='Default']")
$defaultConnection.SetAttribute('connectionString',$cs)
foreach ($name in @('TestAutomation','UpdateServer')) {
    $entry = $defaultConnection.CloneNode($true)
    $entry.SetAttribute('name',$name)
    $null = $xml.configuration.connectionStrings.AppendChild($entry)
}
$settings = @{
    'IdentityServer.Integration.Authority' = $identityUrl
    'IdentityServer.Integration.ClientId' = $seed.OrchestratorClientsConfig.MasterClient.ClientId
    'IdentityServer.Integration.ClientSecret' = $seed.OrchestratorClientsConfig.MasterClient.ClientSecret
    'IdentityServer.EncryptionKey' = $seed.IdentitySecrets.EncryptionKey
    EncryptionKey = (Read-LabPassword key)
    OrchestratorRootUrl = $orchUrl
    HelpUrl = 'https://docs.uipath.com/orchestrator/v2023.4/docs/'
    'License.ServiceURL' = 'https://activate.uipath.com'
    'Telemetry.Enabled' = 'false'
    'Storage.Location' = '/var/lib/uipath/storage'
    'ResourceCatalogService.ServiceURL' = 'https://localhost:18446'
}
foreach ($key in $settings.Keys) {
    $section = if ($key -in 'EncryptionKey','IdentityServer.EncryptionKey') { 'secureAppSettings' } else { 'appSettings' }
    $entry = $xml.SelectSingleNode("/configuration/$section/add[@key='$key']")
    if (!$entry) {
        $entry = $xml.CreateElement('add')
        $entry.SetAttribute('key',$key)
        $null = $xml.SelectSingleNode("/configuration/$section").AppendChild($entry)
    }
    $entry.SetAttribute('value',$settings[$key])
}
$xml.Save((Join-Path $config 'orchestrator.config'))
$fileCredential = @{FilePath='/run/uipath-lab/tls.pfx'; Password=[IO.File]::ReadAllText((Join-Path $tls 'pfx-password'))}
Save-Json @{
    ConnectionStrings = @{DefaultConnection=$cs}
    EncryptionSettings = @{EncryptionKey=$seed.IdentitySecrets.EncryptionKey}
    AppSettings = @{
        IdentityServerAddress=$identityUrl
        OrchestratorUrl=$orchUrl
        WebServer=@{PathBase='/identity'}
        EnableBasicAuthenticationApis=$true
        AuthenticationInformationEnabled=$true
        UseNewOrganizationPicker=$true
        AdditionalAudiences='OrchestratorApiUserAccess,UiPath.Orchestrator'
        SigningCredentialSettings=@{FileLocation=@{SigningCredential=$fileCredential}}
        DatabaseProtectionSettings=@{ActiveEncryptionKeyName='EncryptionKey2021'; EncryptionKey2021=(Read-LabPassword idKey)}
        LoadBalancerSettings=@{UseSQLServerCache=$true}
        SendGridSettings=@{SendGridSmtpSecret='unused-local-lab-placeholder'}
    }
    TelemetrySettings=@{Enabled=$true; ApplicationName='identity-service'}
    ApplicationInsights=@{ConnectionString='InstrumentationKey=00000000-0000-0000-0000-000000000001;IngestionEndpoint=http://127.0.0.1:9/'}
    NLog=@{targets=@{console=@{type='Console'; layout='${level} ${logger} ${message} ${exception:format=tostring}'}}}
} 'identity.json'
Save-Json @{
    ConnectionStrings=@{DefaultConnection=$cs}
    S2S=@{Authority=$identityUrl}
    Delegation=@{Authority=$identityUrl}
    JWT=@{Authority=$identityUrl}
    TelemetrySettings=@{Enabled=$false}
} 'catalog.json'
Save-Json @{
    OrchestratorSqlClientSettings=@{ConnectionString=$cs}
    LedgerConfiguration=@{Subscribers=@(@{ConnectionString=$cs})}
} 'webhooks.json'
Write-Output $config
