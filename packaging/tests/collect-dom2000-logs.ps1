# Run from Windows PowerShell 5.1. On other platforms test the embedded body.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
Add-Type -AssemblyName System.IO.Compression.FileSystem
$windowsHost = [Environment]::OSVersion.Platform -eq 'Win32NT'
# macOS redirects /var via a symlink, which the collector intentionally skips.
$tempRoot = [IO.Path]::GetTempPath()
if (!$windowsHost -and $tempRoot.StartsWith('/var/') -and [IO.Directory]::Exists("/private$tempRoot")) {
    $tempRoot = "/private$tempRoot"
}
$base = Join-Path $tempRoot ('domtest-' + [guid]::NewGuid().ToString('N'))
$bin = Join-Path $base 'Сборщик журнала!'
$bat = Join-Path $bin 'collect-dom2000-logs.bat'
$fixture = Join-Path $base 'Программа и файлы'
$logs = Join-Path $base 'Архив теста'
$enc = [Text.Encoding]::GetEncoding(1251)

function Check($condition, $why) {
    if (!$condition) { throw $why }
}

function Run-Collector($folder, $expected) {
    if ($windowsHost) {
        & $bat $folder --no-pause | Out-Host
    } else {
        $env:DOM_LOG_SELF = $bat
        $env:DOM_LOG_ROOT = $folder
        & (Get-Process -Id $PID).Path -NoProfile -NonInteractive -Command '$text = [IO.File]::ReadAllText($env:DOM_LOG_SELF); & ([scriptblock]::Create(($text -split ''(?m)^# PowerShell\r?$'', 2)[1]))' | Out-Host
    }
    Check ($LASTEXITCODE -eq $expected) "Exit code $LASTEXITCODE, expected $expected"
    Check (@(Get-ChildItem -LiteralPath $bin -Force | Where-Object { $_.Extension -notin '.bat','.zip' }).Count -eq 0) 'Leftover temporary file'
}

function Check-Archive($path, $expected) {
    $zip = [IO.Compression.ZipFile]::OpenRead($path)
    try {
        $manifest = $zip.GetEntry('manifest.txt')
        Check ($null -ne $manifest) 'Missing manifest'
        $reader = [IO.StreamReader]::new($manifest.Open())
        try { $report = $reader.ReadToEnd() } finally { $reader.Dispose() }
        Check (!$report.Contains($base)) 'Local path in manifest'
        Check ($report.Contains("Files: $($expected.Count) ")) 'Incorrect count'
        $actual = @()
        foreach ($entry in $zip.Entries) {
            if ($entry.FullName -eq 'manifest.txt') { continue }
            Check ($entry.FullName -match '^source-\d+/2023/Март_2023\.txt$') "Unexpected entry $($entry.FullName)"
            Check ($report.Contains($entry.FullName)) 'Missing manifest row'
            $stream = $entry.Open()
            $data = [IO.MemoryStream]::new()
            try { $stream.CopyTo($data); $actual += [Convert]::ToBase64String($data.ToArray()) }
            finally { $stream.Dispose(); $data.Dispose() }
        }
        Check ($actual.Count -eq $expected.Count) 'Missing or duplicate entry'
        foreach ($bytes in $expected) { Check ($actual -contains $bytes) 'Contents changed' }
    } finally { $zip.Dispose() }
}

try {
    $year = Join-Path $logs '2023'
    $zur = Join-Path $fixture '1Dom2000.zur/2023'
    foreach ($dir in @($bin, $year, $zur)) { [void][IO.Directory]::CreateDirectory($dir) }
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot '../collect-dom2000-logs.bat') -Destination $bat
    $first = Join-Path $year 'Март_2023.txt'
    $other = Join-Path $zur 'Март_2023.txt'
    $one = $enc.GetBytes('01.03.2023 04:05:06  Тест' + [Environment]::NewLine)
    $two = $enc.GetBytes(('Длинная тестовая строка' * 10000))
    [IO.File]::WriteAllBytes($first, $one)
    [IO.File]::WriteAllBytes($other, $two)
    $expected = @([Convert]::ToBase64String($one), [Convert]::ToBase64String($two))
    foreach ($name in 'не_журнал.txt','Март_2023.db','Март_2024.txt','Notes_2023.txt','test.ini') {
        [IO.File]::WriteAllText((Join-Path $year $name), 'Not a log')
    }
    $settings = "[Настройки]$([Environment]::NewLine)Имя журнал=../Архив теста"
    foreach ($ini in 'Dom2000.ini','1Dom2000.ini') {
        [IO.File]::WriteAllText((Join-Path $fixture $ini), $settings, $enc)
    }

    $writer = [IO.File]::Open($first, 'Open', 'ReadWrite', 'ReadWrite')
    try { Run-Collector $fixture 0 } finally { $writer.Dispose() }
    $files = [IO.Directory]::GetFiles($bin, 'DOM2000-logs-*.zip')
    Check ($files.Length -eq 1) 'Expected exactly one ZIP'
    Check-Archive $files[0] $expected

    Run-Collector $fixture 0
    Check ([IO.Directory]::GetFiles($bin,'*.zip').Length -eq 2) 'Overwrote previous ZIP'
    Check-Archive $files[0] $expected
    $empty = Join-Path $base 'empty'
    [void][IO.Directory]::CreateDirectory($empty)
    Run-Collector $empty 2
    Check ([IO.Directory]::GetFiles($bin,'*.zip').Length -eq 2) 'Empty ZIP produced'

    if ($windowsHost) {
        $before = [IO.Directory]::GetFiles($bin,'*.zip')
        $locked = [IO.File]::Open($first, 'Open', 'ReadWrite', 'None')
        try {
            Run-Collector $year 2
            Run-Collector $fixture 3
        } finally { $locked.Dispose() }
        $partial = @([IO.Directory]::GetFiles($bin,'*.zip') | Where-Object { $_ -notin $before })
        Check ($partial.Count -eq 1) 'Expected just one partial ZIP'
        Check-Archive $partial[0] @($expected[1])

        $redirect = Join-Path $empty '2023'
        [void](New-Item -ItemType Junction -Path $redirect -Target $year)
        try { Run-Collector $empty 2 } finally { [IO.Directory]::Delete($redirect) }
    }
    Check ([Convert]::ToBase64String([IO.File]::ReadAllBytes($first)) -eq $expected[0]) 'Changed source'
    Check ([Convert]::ToBase64String([IO.File]::ReadAllBytes($other)) -eq $expected[1]) 'Changed source'
    Write-Host 'DOM2000 log collection tests passed.'
} finally {
    if ([IO.Directory]::Exists($base)) { [IO.Directory]::Delete($base, $true) }
}
exit 0
