# Packages the Photoshop plugin as .ccx

$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$outDir = Join-Path $here "..\target"
New-Item -ItemType Directory -Force $outDir | Out-Null
$zip = Join-Path $outDir "lapsit-ps-plugin.zip"
$ccx = Join-Path $outDir "lapsit-ps-plugin.ccx"
Remove-Item $zip, $ccx -ErrorAction SilentlyContinue
tar.exe -a -cf $zip -C $here manifest.json index.html index.js lapsit.js icons
if ($LASTEXITCODE -ne 0) { throw "打包失败" }
Move-Item $zip $ccx
Write-Output (Resolve-Path $ccx).Path
