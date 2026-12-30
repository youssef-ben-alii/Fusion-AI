# Gets this PC ready to change and build Fusion. It asks before each installation.
#   irm https://raw.githubusercontent.com/youssef-ben-alii/Fusion-AI/main/setup-dev.ps1 | iex
# With -Check it only looks, and ends with code 1 when something is missing.
param([switch]$Check)

function Find-CppTools {
    $where = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
    if (-not (Test-Path $where)) { return $false }
    [bool](& $where -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath)
}

function Find-Python {
    # Windows has a fake "python" that only opens the Store.
    $found = Get-Command python -ErrorAction SilentlyContinue
    [bool]($found -and $found.Source -notlike '*\WindowsApps\*')
}

# Programs installed a moment ago are not in the PATH of this window yet.
function Update-Path {
    $kept = [Environment]::GetEnvironmentVariable('Path', 'Machine') + ';' + [Environment]::GetEnvironmentVariable('Path', 'User')
    $have = $env:Path -split ';'
    $new = $kept -split ';' | Where-Object { $_ -and $have -notcontains $_ }
    if ($new) { $env:Path = $env:Path.TrimEnd(';') + ';' + ($new -join ';') }
}

$tools = @(
    @{ Name = 'Git'; Why = 'gets the code'; Id = 'Git.Git'; Test = { [bool](Get-Command git -ErrorAction SilentlyContinue) } }
    @{ Name = 'C++ build tools'; Why = 'Rust needs them, several GB'; Id = 'Microsoft.VisualStudio.2022.BuildTools'; Test = { Find-CppTools }
       More = '--override', '--passive --wait --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended' }
    @{ Name = 'Rust'; Why = 'the language of Fusion'; Id = 'Rustlang.Rustup'; Test = { [bool](Get-Command cargo -ErrorAction SilentlyContinue) } }
    @{ Name = 'Python'; Why = 'only for the tests'; Id = 'Python.Python.3.12'; Test = { Find-Python } }
)

Update-Path
$missing = @()
foreach ($tool in $tools) {
    $label = '{0,-16} {1}' -f $tool.Name, $tool.Why
    if (& $tool.Test) { Write-Host "[ready]   $label" -ForegroundColor Green; continue }
    Write-Host "[missing] $label" -ForegroundColor Yellow
    if (-not $Check -and (Read-Host "Install $($tool.Name) now? (y/n)") -match '^\s*y') {
        $more = @($tool.More | Where-Object { $_ })
        winget install --id $tool.Id -e --source winget @more
        Update-Path
        if (& $tool.Test) { Write-Host "[ready]   $($tool.Name)" -ForegroundColor Green; continue }
        Write-Host "$($tool.Name) is not ready yet. If it was just installed, open a new terminal and run this script again."
    }
    $missing += $tool.Name
}

if ($missing) {
    Write-Host "`nStill missing: $($missing -join ', ')." -ForegroundColor Yellow
    if ($Check) { exit 1 }
} else {
    Write-Host "`nEverything is ready." -ForegroundColor Green
    if (Test-Path 'app\tauri.conf.json') {
        Write-Host "  cargo run -p fusion            open Fusion from this code`n  cargo test -p fusion-engine    run all tests"
    } else {
        Write-Host "Get the code, in a short folder like C:\code:`n  git clone https://github.com/youssef-ben-alii/Fusion-AI.git`n  cd Fusion-AI`n  cargo run -p fusion"
    }
}
