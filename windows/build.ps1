param(
    [Parameter(Mandatory=$true)][string]$Worker,
    [string]$Out='dist/AgentMobile',
    [switch]$Fixture,
    [switch]$Smoke
)
$ErrorActionPreference='Stop'
$root=Split-Path $PSScriptRoot
$fx=Join-Path $env:WINDIR 'Microsoft.NET/Framework64/v4.0.30319'
$wpf=Join-Path $fx 'WPF'
$compiler=Join-Path $fx 'csc.exe'
$dest=(New-Item -Path $Out -ItemType Directory -Force).FullName
$runtime=(New-Item -Path "$dest\runtime" -ItemType Directory -Force).FullName
Copy-Item -LiteralPath $Worker -Destination "$runtime\AgentMobile.Usb.exe" -Force
$hash=(Get-FileHash -Algorithm SHA256 "$runtime\AgentMobile.Usb.exe").Hash
$temp=New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
try {
    Set-Content "$temp\Build.cs" -Encoding ASCII -Value ('internal static class Build { internal const string WorkerHash="'+$hash+'"; }')
    $png=[IO.File]::ReadAllBytes("$root\docs\media\icon.png")
    $icon=[byte[]](0,0,1,0,1,0,0,0,0,0,1,0,32,0)+[BitConverter]::GetBytes([int]$png.Length)+[BitConverter]::GetBytes([int]22)+$png
    [IO.File]::WriteAllBytes("$temp\AgentMobile.ico",$icon)
    $sources=(Get-ChildItem -LiteralPath $PSScriptRoot -Filter '*.cs').FullName
    $defines=if($Fixture){"DESKTOP,FIXTURE"}else{"DESKTOP"}
    & $compiler /nologo /target:winexe /platform:x64 /optimize+ /codepage:65001 /warnaserror+ "/define:$defines" /main:Desktop `
        "/out:$dest\AgentMobile.exe" "/win32icon:$temp\AgentMobile.ico" `
        "/resource:$PSScriptRoot\Shell.xaml,Shell.xaml" "/resource:$root\docs\media\icon.png,Logo.png" `
        "/reference:$wpf\WindowsBase.dll" "/reference:$wpf\PresentationCore.dll" "/reference:$wpf\PresentationFramework.dll" `
        /reference:System.Management.dll /reference:System.Xaml.dll /reference:System.Xml.dll `
        "$temp\Build.cs" "$root\scripts\iphone-filter\Setup.cs" @sources
    if($LASTEXITCODE){throw 'AgentMobile build failed'}
    Copy-Item "$root\NOTICE.md" "$dest\NOTICE.txt"
    Copy-Item "$root\LICENSE" "$dest\LICENSE.txt"
    if($Smoke){
        $proc=Start-Process "$dest\AgentMobile.exe" -ArgumentList '--self-test' -WorkingDirectory $temp.FullName -PassThru
        if(!$proc.WaitForExit(45000)){$proc.Kill();throw 'UI test timed out'}
        if($proc.ExitCode -ne 0){
            if(Test-Path "$temp\SelfTestError.txt"){Get-Content "$temp\SelfTestError.txt"}
            throw "UI tests failed $($proc.ExitCode)"
        }
        Get-Content "$temp\Smoke.txt"
        $null=New-Item "$dest\..\ui-test" -ItemType Directory -Force
        Copy-Item "$temp\*.png" "$dest\..\ui-test/"
    }
} finally {Remove-Item -LiteralPath $temp.FullName -Recurse -Force}
