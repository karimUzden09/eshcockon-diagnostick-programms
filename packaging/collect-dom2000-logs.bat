@echo off
setlocal DisableDelayedExpansion
set "DOM_LOG_SELF=%~f0"
set "DOM_LOG_ROOT=%~f1"
"%SystemRoot%\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -Command "$text = [IO.File]::ReadAllText($env:DOM_LOG_SELF); & ([scriptblock]::Create(($text -split '(?m)^# PowerShell\r?$', 2)[1]))"
set "result=%errorlevel%"
if /i not "%~2"=="--no-pause" pause
exit /b %result%

# PowerShell
# This file is UTF-8. Only the ASCII header above runs in cmd.exe.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version 2
Add-Type -AssemblyName System.IO.Compression

$beside = [IO.Path]::GetDirectoryName($env:DOM_LOG_SELF)
$share = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
$sources = [Collections.Generic.List[string]]::new()
$jobs = [Collections.Generic.List[object]]::new()
$seen = @{}
$script:omitted = 0

function Report-Skip($path, $reason) {
    $script:omitted++
    Write-Host "Пропуск ($reason)  $path"
}

# Check the local volume and every component before listing or opening anything.
function Test-LocalPath([string]$path) {
    $volume = [IO.Path]::GetPathRoot($path)
    if (!$volume -or $volume -match '^[\\/]{2}') { throw 'Сетевой путь' }
    $drive = [IO.DriveInfo]::new($volume)
    if ($drive.DriveType -in 'NoRootDirectory','CDRom') { return $false }
    if ($drive.DriveType -notin 'Fixed','Removable','Ram') { throw 'Не локальный диск' }
    $part = $volume
    foreach ($name in $path.Substring($volume.Length).Split('\/'.ToCharArray())) {
        if (!$name) { continue }
        $part = [IO.Path]::Combine($part, $name)
        try { $attr = [IO.File]::GetAttributes($part) }
        catch [IO.DirectoryNotFoundException], [IO.FileNotFoundException] { return $false }
        if ($attr -band [IO.FileAttributes]::ReparsePoint) { throw 'Ссылка или точка подключения' }
    }
    return $true
}

function Add-Source($path) {
    try {
        $path = [IO.Path]::GetFullPath($path)
        if ($path.Length -gt [IO.Path]::GetPathRoot($path).Length) { $path = $path.TrimEnd('\/'.ToCharArray()) }
        if ($sources -notcontains $path -and (Test-LocalPath $path)) { $sources.Add($path) }
    } catch { Report-Skip $path $_.Exception.Message }
}

# Snapshot the initial length only. Never chase appended records or hold the
# original open during compression. Drop the entire snapshot on a short read.
function Copy-Snapshot($path, [IO.Stream]$to, [long]$limit = [long]::MaxValue) {
    if (!(Test-LocalPath $path)) { throw 'Файл исчез' }
    $file = [IO.File]::Open($path, 'Open', 'Read', $share)
    try {
        $left = $file.Length
        if ($left -gt $limit) { throw 'Слишком большой файл настроек' }
        $buffer = [byte[]]::new(131072)
        while ($left -gt 0) {
            $count = $file.Read($buffer, 0, [int][Math]::Min($left, [long]$buffer.Length))
            if (!$count) { throw 'Файл изменился при чтении' }
            $to.Write($buffer, 0, $count)
            $left -= $count
        }
        if ($file.Length -lt $to.Length) { throw 'Файл укоротился при чтении' }
    } finally { $file.Dispose() }
    $to.Position = 0
}

function Read-Settings($ini) {
    $mem = [IO.MemoryStream]::new()
    try {
        Copy-Snapshot $ini $mem 1MB
        $bytes = $mem.ToArray()
    } finally { $mem.Dispose() }
    try { $text = [Text.UTF8Encoding]::new($false,$true).GetString($bytes) }
    catch [Text.DecoderFallbackException] { $text = [Text.Encoding]::GetEncoding(1251).GetString($bytes) }
    $settings = $false
    foreach ($line in ($text.TrimStart([char]0xFEFF) -split '\r?\n')) {
        if ($line -match '^\s*\[([^\]]+)\]') { $settings = $Matches[1].Trim() -eq 'Настройки' }
        if ($settings -and $line -match '^\s*Имя\s+журнал\s*=\s*(.+)$') {
            $value = $Matches[1].Trim().Trim('"')
            if (!$value) { return }
            if ($value -match '^[\\/]{2}|^[A-Za-z]:(?![\\/])') { throw 'Нужен путь на локальном диске' }
            Add-Source ([IO.Path]::Combine([IO.Path]::GetDirectoryName($ini), $value))
            return
        }
    }
}

# Search only a known installation directory, its data/*.zur folders and
# the journal location in its INI. Do not recurse into unrelated folders.
function Find-Sources($folder) {
    try {
        if (!(Test-LocalPath $folder)) { return }
        Add-Source $folder
        Add-Source ([IO.Path]::Combine($folder,'data'))
        foreach ($zur in [IO.Directory]::GetDirectories($folder,'*.zur')) {
            if ([IO.Path]::GetExtension($zur) -eq '.zur') { Add-Source $zur }
        }
        foreach ($ini in [IO.Directory]::GetFiles($folder,'*Dom2000.ini')) {
            if ([IO.Path]::GetExtension($ini) -ne '.ini') { continue }
            try { Read-Settings $ini }
            catch { Report-Skip $ini $_.Exception.Message }
        }
    } catch { Report-Skip $folder $_.Exception.Message }
}

function Find-Months($folder, $id) {
    try {
        if ([IO.Path]::GetFileName($folder) -match '^\d{4}$') { $years = @($folder) }
        else { $years = [IO.Directory]::GetDirectories($folder,'????') }
        foreach ($dir in $years) {
            $year = [IO.Path]::GetFileName($dir)
            if ($year -notmatch '^[0-9]{4}$') { continue }
            try {
                if (!(Test-LocalPath $dir)) { throw 'Каталог исчез' }
                foreach ($path in [IO.Directory]::GetFiles($dir)) {
                    $name = [IO.Path]::GetFileName($path)
                    if (!($name -match "^(.+)_$year\.txt$")) { continue }
                    if ($months -notcontains $Matches[1]) { continue }
                    if ($seen.ContainsKey($path)) { continue }
                    $seen[$path] = $true
                    $jobs.Add(@{ path = $path; entry = "$id/$year/$name" })
                }
            } catch { Report-Skip $dir $_.Exception.Message }
        }
    } catch { Report-Skip $folder $_.Exception.Message }
}

function Open-Archive {
    $base = 'DOM2000-logs-' + (Get-Date -Format 'yyyyMMdd-HHmmss') + '-' + [Guid]::NewGuid().ToString('N').Substring(0,8)
    $destinations = @($beside)
    if ($env:USERPROFILE) { $destinations += [IO.Path]::Combine($env:USERPROFILE, 'Desktop') }
    foreach ($dir in $destinations) {
        if (!$dir) { continue }
        try {
            if (!(Test-LocalPath $dir)) { continue }
            $path = [IO.Path]::Combine($dir, "$base.zip.part")
            return [IO.File]::Open($path, 'CreateNew', 'Write', 'None')
        } catch { Write-Host "Не удалось создать архив в $dir  $($_.Exception.Message)" }
    }
    throw 'Нет доступной папки для архива. Скопируйте BAT в локальную папку с правом записи.'
}

function Write-Archive {
    $output = Open-Archive
    $part = $output.Name
    $final = $part.Substring(0, $part.Length - '.part'.Length)
    $saved = 0
    $manifest = [Collections.Generic.List[string]]::new()
    $manifest.Add('DOM2000  ' + [DateTimeOffset]::Now.ToString('o'))
    try {
        try {
            $zip = [IO.Compression.ZipArchive]::new($output, 'Create', $true, [Text.Encoding]::UTF8)
            try {
                foreach ($job in $jobs) {
                    # Random, exclusive, delete-on-close staging bounds RAM on x86.
                    $temp = [IO.Path]::Combine([IO.Path]::GetDirectoryName($part), [IO.Path]::GetRandomFileName())
                    # Windows PowerShell 5.1 also sees FileSystemRights overloads.
                    $snap = [IO.FileStream]::new(
                        $temp, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite,
                        [IO.FileShare]::None, 131072, [IO.FileOptions]::DeleteOnClose
                    )
                    try {
                        try { Copy-Snapshot $job.path $snap }
                        catch {
                            Report-Skip $job.path $_.Exception.Message
                            $manifest.Add("SKIPPED  $($job.entry)")
                            continue
                        }
                        $stream = $zip.CreateEntry($job.entry, 'Fastest').Open()
                        try { $snap.CopyTo($stream) } finally { $stream.Dispose() }
                        $manifest.Add("$($snap.Length) bytes  $($job.entry)")
                        $saved++
                        Write-Host "Скопирован  $($job.path)"
                    } finally { $snap.Dispose() }
                }
                $manifest.Add("Files: $saved  Skips: $script:omitted")
                $writer = [IO.StreamWriter]::new($zip.CreateEntry('manifest.txt').Open(), [Text.Encoding]::UTF8)
                try { $writer.WriteLine([string]::Join([Environment]::NewLine, $manifest.ToArray())) }
                finally { $writer.Dispose() }
            } finally { $zip.Dispose() }
        } finally { $output.Dispose() }
        if (!$saved) { Write-Host 'Не удалось прочитать журналы. Архив не создан.'; return 2 }
        [IO.File]::Move($part, $final)
    } finally {
        if ([IO.File]::Exists($part)) { [IO.File]::Delete($part) }
    }
    Write-Host "Архив  $final"
    Write-Host "Собрано файлов  $saved"
    if ($script:omitted) { Write-Host "Неполный сбор. Пропусков  $script:omitted"; return 3 }
    return 0
}

try {
    $months = foreach ($culture in @([cultureinfo]::CurrentCulture, [cultureinfo]'ru-RU', [cultureinfo]'en-US')) {
        $culture.DateTimeFormat.MonthNames
        $culture.DateTimeFormat.MonthGenitiveNames
    }
    Write-Host 'Поиск месячных журналов DOM2000...'
    if ($env:DOM_LOG_ROOT) {
        Find-Sources ([IO.Path]::GetFullPath($env:DOM_LOG_ROOT))
    } else {
        $installations = @($beside, 'C:\DOM2', 'D:\DOM1', 'C:\Data')
        # A visible EXE path only helps locate its INI. No elevated access needed.
        foreach ($app in (Get-Process -Name 'Dom2000','1Dom2000' -ErrorAction SilentlyContinue)) {
            try {
                $exe = $app.Path
                if (!$exe) { throw 'Путь к программе недоступен' }
                $dir = [IO.Path]::GetDirectoryName($exe)
                if ($installations -notcontains $dir) { $installations += $dir }
            } catch { Report-Skip 'DOM2000' $_.Exception.Message }
        }
        foreach ($dir in $installations) { Find-Sources $dir }
    }
    $n = 0
    foreach ($source in $sources) {
        $n++
        $id = 'source-{0:D2}' -f $n
        Write-Host "$id  $source"
        Find-Months $source $id
    }
    if (!$jobs.Count) {
        Write-Host 'Журналы не найдены. Перетащите папку с журналами или программой на BAT.'
        exit 2
    }
    $result = Write-Archive
    exit $result
} catch {
    Write-Host "Ошибка сбора  $($_.Exception.Message)"
    exit 1
}
