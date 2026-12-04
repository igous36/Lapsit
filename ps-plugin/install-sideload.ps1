# 不经过 Creative Cloud，直接把插件装进 UXP 的外部插件目录并登记。Photoshop 不是用 Creative Cloud 装的、
# 双击 .ccx 装不上时用这个。需要管理员权限：右键 PowerShell →“以管理员身份运行”，再运行
#   powershell -NoProfile -ExecutionPolicy Bypass -File <这个文件>
# 撤销：删掉插件目录，并从 PS.json 里去掉 com.artikit.lapsit 那一条（改之前的 PS.json 备份在 PS.json.bak）。
# -Recorder 指定 lapsit-recorder.exe 的位置，不给就用仓库里的 target\release\lapsit-recorder.exe。
# 插件在 PS 启动时连不上录制服务，就用这个位置把它拉起来。
# -Source 插件文件所在的目录，不给就是这个脚本所在的目录（Lapsit 应用把脚本当文本读进来运行，拿不到脚本路径，会传这个）。
# -Log 把每一步和出错原因写进这个文件（UTF-8），Lapsit 应用失败时显示里面的原因。
# 出错时退出码是 1，最后一行是“ERROR: …”。
param([string]$Recorder, [string]$Source, [string]$Log)
$ErrorActionPreference = "Stop"

function Say([string]$msg) {
    Write-Output $msg
    if ($Log) { [IO.File]::AppendAllText($Log, "$msg`r`n", (New-Object Text.UTF8Encoding $false)) }
}

$step = "检查管理员权限"
try {
    $principal = New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    if (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        throw "没有管理员权限，请用“以管理员身份运行”的 PowerShell 运行"
    }

    $step = "读取插件文件"
    $here = if ($Source) { $Source } else { Split-Path -Parent $MyInvocation.MyCommand.Path }
    $manifest = Get-Content -Raw -Encoding UTF8 (Join-Path $here "manifest.json") | ConvertFrom-Json
    $id = $manifest.id
    $ver = $manifest.version

    $dest = Join-Path $env:CommonProgramFiles "Adobe\UXP\Plugins\External\${id}_$ver"
    $step = "复制插件文件到 $dest"
    New-Item -ItemType Directory -Force $dest | Out-Null
    Copy-Item -Force (Join-Path $here "manifest.json"), (Join-Path $here "index.html"), (Join-Path $here "index.js"), (Join-Path $here "lapsit.js") $dest
    New-Item -ItemType Directory -Force (Join-Path $dest "icons") | Out-Null
    Copy-Item -Force (Join-Path $here "icons\*") (Join-Path $dest "icons")
    Say "已复制到 $dest"

    $step = "写录制服务位置"
    if (-not $Recorder) { $Recorder = Join-Path (Split-Path -Parent $here) "target\release\lapsit-recorder.exe" }
    if (Test-Path $Recorder) {
        $Recorder = (Resolve-Path $Recorder).Path
        $recorderJson = ConvertTo-Json -InputObject @{ path = $Recorder }
        [IO.File]::WriteAllText((Join-Path $dest "recorder.json"), $recorderJson, (New-Object Text.UTF8Encoding $false))
        Say "录制服务位置：$Recorder"
    } else {
        Say "没找到录制服务 $Recorder，插件启动时没法自动拉起它（手动运行一次录制服务后插件会记住位置）。"
    }

    $infoDir = Join-Path $env:ProgramData "Adobe\UXP\PluginsInfo\v1"
    $info = Join-Path $infoDir "PS.json"
    $step = "登记到 $info"
    New-Item -ItemType Directory -Force $infoDir | Out-Null
    $plugins = @()
    if (Test-Path $info) {
        Copy-Item $info "$info.bak" -Force
        $text = Get-Content -Raw -Encoding UTF8 $info
        # 空文件当作还没有登记过插件
        if ($text -and $text.Trim()) {
            try {
                $parsed = $text | ConvertFrom-Json
            } catch {
                throw "PS.json 不是有效的 JSON，没有改动它（$info）"
            }
            $plugins = @($parsed.plugins | Where-Object { $_ -and $_.pluginId -ne $id })
        }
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
    Say "已登记到 $info"
    Say "重启 Photoshop 后生效。"
} catch {
    $line = $_.InvocationInfo.ScriptLineNumber
    Say "ERROR: ${step}时出错：$($_.Exception.Message)（第 $line 行）"
    exit 1
}
exit 0
