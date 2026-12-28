# Inspect the upstream package only. No driver installation, service or device changes.
param([Parameter(Mandatory = $true)][string]$Archive)
$ErrorActionPreference = 'Stop'
$expected = '00004c92cdb99be36e17fb2377165eb97e63b48ba895bfc04a642ea9c3e26d94'
if ((Get-FileHash -LiteralPath $Archive -Algorithm SHA256).Hash -ne $expected) {
    throw 'Unexpected upstream ZIP / 压缩包校验失败'
}
$hashes = [ordered]@{
    'libusb0.sys' = 'cda0070fe4f7c5de5d3bb06fa6d7e29e6f6740c0f2fa319fb5c1af235d78d616'
    'libusb0.dll' = '0cd18719d5701e9cc642fc93a83f13830931d6f29f664fedbdf212bcb7c349bd'
    'install-filter.exe' = '95f4f575639b9a4bf4f8a2f2ee226720cf87fb962aa33b6327ef0c704b63a3c4'
}
Add-Type -AssemblyName System.IO.Compression.FileSystem
$temp = New-Item -ItemType Directory -Path (Join-Path ([IO.Path]::GetTempPath()) ([guid]::NewGuid().ToString()))
$valid = $true
try {
    $zip = [IO.Compression.ZipFile]::OpenRead((Get-Item -LiteralPath $Archive).FullName)
    try {
        foreach ($name in $hashes.Keys) {
            $entry = $zip.GetEntry("libusb-win32-bin-1.4.0.2/bin/amd64/$name")
            $path = Join-Path $temp.FullName $name
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $path)
            if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash -ne $hashes[$name]) {
                throw "Hash mismatch / 校验失败 $name"
            }
            $signature = Get-AuthenticodeSignature -LiteralPath $path
            Write-Output "$name SHA256 OK · Authenticode $($signature.Status)"
            if ($signature.Status -ne 'Valid') { $valid = $false }
        }
    } finally { $zip.Dispose() }
} finally { Remove-Item -LiteralPath $temp.FullName -Recurse -Force }
if (-not $valid) { throw 'Windows trust check failed / Windows 签名验证未通过' }
Write-Output 'Checked files only. Nothing installed / 仅检查文件，未安装'
