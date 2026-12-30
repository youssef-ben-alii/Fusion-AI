# Installs or updates Fusion for this Windows account:
#   irm https://raw.githubusercontent.com/youssef-ben-alii/Fusion-AI/main/install.ps1 | iex
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads very slow in Windows PowerShell
    $from = 'https://github.com/youssef-ben-alii/Fusion-AI/releases/latest/download'

    if (Get-Process -Name fusion -ErrorAction SilentlyContinue) {
        Write-Host 'Fusion is open. Close it, then run this line again.' -ForegroundColor Yellow
        return
    }
    $folder = Join-Path ([IO.Path]::GetTempPath()) ('fusion-' + [guid]::NewGuid())
    New-Item -ItemType Directory $folder | Out-Null
    try {
        [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
        Write-Host 'Downloading Fusion...'
        $setup = Join-Path $folder 'Fusion-setup.exe'
        Invoke-WebRequest "$from/Fusion-setup.exe" -OutFile $setup -UseBasicParsing
        Invoke-WebRequest "$from/Fusion-setup.exe.sha256" -OutFile "$setup.sha256" -UseBasicParsing
        $want = (Get-Content "$setup.sha256" -Raw).Trim().Split(' ')[0]
        if ((Get-FileHash $setup -Algorithm SHA256).Hash -ne $want) { throw 'The download is damaged. Please try again.' }

        Write-Host 'Installing...'
        $done = Start-Process $setup -ArgumentList '/P' -Wait -PassThru
        if ($done.ExitCode -ne 0) { throw "The installer stopped with code $($done.ExitCode)." }
        Write-Host 'Fusion is installed. Open it from the Start menu.' -ForegroundColor Green
    } finally {
        Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
    }

    # Say what is missing, but never install it without asking.
    $has = { param($name) [bool](Get-Command $name -ErrorAction SilentlyContinue) }
    $missing = @()
    if (-not (& $has 'git')) { $missing += 'Git:             winget install --id Git.Git -e' }
    if (-not (& $has 'docker')) { $missing += 'Docker Desktop:  winget install --id Docker.DockerDesktop -e' }
    $ai = @('claude', 'codex', 'agy', 'ollama' | Where-Object { & $has $_ })
    if (-not $ai -and -not (Get-AppxPackage OpenAI.Codex -ErrorAction SilentlyContinue)) {
        $missing += 'At least one AI: winget install --id Anthropic.ClaudeCode -e   (or another one, see the README)'
    }
    if ($missing) {
        Write-Host "`nFusion also needs:" -ForegroundColor Yellow
        $missing | ForEach-Object { Write-Host "  $_" }
        Write-Host 'Fusion can install them for you when you open it. Or copy a line above.'
    }
}
