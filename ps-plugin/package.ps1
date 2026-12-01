# 把插件打成 .ccx（就是带 manifest.json 的 zip），输出到 target\lapsit-ps-plugin.ccx。
# 用 Windows 自带的 tar 打包：PowerShell 5.1 的 Compress-Archive 会把路径写成反斜杠，安装时认不出 icons 目录。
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
