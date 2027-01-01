# What the translations lack. Without arguments, a count for each language; with one, its missing texts, ready to paste
# into the files:  .\lang.ps1 es
param([string]$Language)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$utf8 = [Text.UTF8Encoding]::new($false)
$codes = Get-ChildItem "$root\shared\lang\*.txt" | ForEach-Object BaseName
if ($Language -and $Language -notin $codes) { throw "there is no shared\lang\$Language.txt" }

# folder of the language files -> folders of its sources
$projects = [ordered]@{ "$root\shared\lang" = "$root\shared", "$root\plugins\sdk" }
foreach ($d in @(Get-ChildItem "$root\apps", "$root\plugins" -Directory) + @(Get-Item "$root\installer", "$root\online")) {
    if ((Test-Path "$($d.FullName)\Cargo.toml") -and (Test-Path "$($d.FullName)\src")) { $projects["$($d.FullName)\lang"] = @("$($d.FullName)\src") }
}

function Read-Texts([string]$file) {
    # the English texts that have a translation
    $have = [Collections.Generic.HashSet[string]]::new()
    if (Test-Path $file) {
        $key = ''
        foreach ($l in [IO.File]::ReadAllLines($file, $utf8)) {
            if ($l.StartsWith("`t")) { if ($key) { [void]$have.Add($key) } } elseif ($l.StartsWith('#')) { $key = '' } else { $key = $l }
        }
    }
    , $have
}

# lang\en.txt has every text by source file, also the ones of tables, which no macro marks
$english = [Collections.Generic.Dictionary[string,string]]::new()
$known = [Collections.Generic.HashSet[string]]::new()
$source = ''
foreach ($l in [IO.File]::ReadAllLines("$root\lang\en.txt", $utf8)) {
    if ($l.StartsWith('# ')) { $source = $l.Substring(2) } elseif ($l) { $l = $l.Replace('\"', '"'); [void]$known.Add($l); $english[$l] = $source }
}

$str = '"((?:[^"\\]|\\.)*)"'
$count = @{}; foreach ($c in $codes) { $count[$c] = 0 }
$new = [Collections.Generic.HashSet[string]]::new()
foreach ($dir in $projects.Keys) {
    $texts = [Collections.Generic.HashSet[string]]::new()
    foreach ($f in Get-ChildItem $projects[$dir] -Recurse -Filter *.rs | Where-Object { $_.Name -ne 'i18n.rs' }) {
        $s = [IO.File]::ReadAllText($f.FullName, $utf8)
        foreach ($m in [regex]::Matches($s, "\bt[rf]!\(\s*$str")) { [void]$texts.Add($m.Groups[1].Value.Replace('\"', '"').Replace("\'", "'")) }
        foreach ($m in [regex]::Matches($s, "\btn!\([^`"]*?,\s*$str,\s*$str")) { [void]$texts.Add(($m.Groups[1].Value + '|' + $m.Groups[2].Value).Replace('\"', '"')) }
    }
    $rel = $dir.Substring($root.Length + 1).Replace('\', '/') -replace '/lang$', '/'
    foreach ($e in $english.GetEnumerator()) {
        if ($e.Value.StartsWith($rel) -or ($rel -eq 'shared/' -and $e.Value.StartsWith('plugins/sdk/'))) { [void]$texts.Add($e.Key) }
    }
    $keys = $texts | ForEach-Object { if ($_.StartsWith('#')) { "\$_" } else { $_ } } | Where-Object { $_ -match '[A-Za-z]{2}' } | Sort-Object
    foreach ($k in $keys) { if (-not $known.Contains($k)) { [void]$new.Add($k) } }
    foreach ($c in $codes) {
        $have = Read-Texts "$dir\$c.txt"
        $missing = @($keys | Where-Object { -not $have.Contains($_) })
        $count[$c] += $missing.Count
        if ($Language -eq $c -and $missing) { "`n# $rel" + "lang/$c.txt"; $missing }
    }
}
if (-not $Language) {
    foreach ($c in $codes) { "$c  $($count[$c]) without a translation (a text that stays the same counts too)" }
    if ($new.Count) { "$($new.Count) texts of the code aren't in lang\en.txt yet:"; $new | Sort-Object | ForEach-Object { "  $_" } }
}
