# 不经过 Creative Cloud，直接把插件装进 UXP 的外部插件目录并登记。Photoshop 不是用 Creative Cloud 装的、
# 双击 .ccx 装不上时用这个。需要管理员权限：右键 PowerShell →“以管理员身份运行”，再运行
#   powershell -NoProfile -ExecutionPolicy Bypass -File <这个文件>
# 撤销：删掉插件目录，并从 PS.json 里去掉 com.artikit.lapsit 那一条（改之前的 PS.json 备份在 PS.json.bak）。
#Requires -RunAsAdministrator
$ErrorActionPreference = "Stop"
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$manifest = Get-Content -Raw -Encoding UTF8 (Join-Path $here "manifest.json") | ConvertFrom-Json
$id = $manifest.id
$ver = $manifest.version

$dest = Join-Path $env:CommonProgramFiles "Adobe\UXP\Plugins\External\${id}_$ver"
New-Item -ItemType Directory -Force $dest | Out-Null
Copy-Item -Force (Join-Path $here "manifest.json"), (Join-Path $here "index.html"), (Join-Path $here "index.js"), (Join-Path $here "lapsit.js") $dest
Copy-Item -Force -Recurse (Join-Path $here "icons") $dest

$infoDir = Join-Path $env:ProgramData "Adobe\UXP\PluginsInfo\v1"
$info = Join-Path $infoDir "PS.json"
New-Item -ItemType Directory -Force $infoDir | Out-Null
$plugins = @()
if (Test-Path $info) {
    Copy-Item $info "$info.bak" -Force
    $plugins = @((Get-Content -Raw -Encoding UTF8 $info | ConvertFrom-Json).plugins | Where-Object { $_ -and $_.pluginId -ne $id })
}
$plugins += [pscustomobject][ordered]@{
    hostMinVersion = $manifest.host.minVersion
    name           = $manifest.name
    path           = "`$localPlugins\External\${id}_$ver"
    pluginId       = $id
    status         = "enabled"
    type           = "uxp"
    versionString  = $ver
}
$json = ConvertTo-Json -InputObject @{ plugins = @($plugins) } -Depth 5
[IO.File]::WriteAllText($info, $json, (New-Object Text.UTF8Encoding $false))
Write-Output "已安装到 $dest"
Write-Output "已登记到 $info"
Write-Output "重启 Photoshop 后生效。"
