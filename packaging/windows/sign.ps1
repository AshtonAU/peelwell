$ErrorActionPreference = "Stop"
$pfx = New-TemporaryFile
try {
    [IO.File]::WriteAllBytes($pfx.FullName, [Convert]::FromBase64String($env:WINDOWS_CERTIFICATE_PFX))
    $password = ConvertTo-SecureString $env:WINDOWS_CERTIFICATE_PASSWORD -AsPlainText -Force
    $cert = Get-PfxCertificate -FilePath $pfx.FullName -Password $password
    foreach ($program in "peelwell", "peelwell-device", "peelwell-order", "peelwell-layers", "peelwell-mcp") {
        $signature = Set-AuthenticodeSignature -FilePath "target/release/$program.exe" -Certificate $cert -HashAlgorithm SHA256 -TimestampServer "http://timestamp.digicert.com"
        if ($signature.Status -ne "Valid") { throw "Signing $program failed ($($signature.Status))" }
    }
} finally {
    Remove-Item -Force $pfx
}
