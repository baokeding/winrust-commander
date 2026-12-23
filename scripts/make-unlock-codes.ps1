# Makes unlock codes for the trial (plugins\rust-explorer\src\trial.rs) and adds their hashes to codes.bin.
#   powershell -ExecutionPolicy Bypass -File scripts\make-unlock-codes.ps1 -Out D:\somewhere\private [-Count 5000] [-PerFile 500]
# The codes themselves go to -Out, one per line, PerFile in each file. That folder is worth money: never into the repository.
# Codes only work in setups built afterwards. Hashes already in codes.bin stay, so codes that were sold keep working.
param([Parameter(Mandatory)][string]$Out, [int]$Count = 5000, [int]$PerFile = 500)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$Out = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Out)
if (($Out + '\').StartsWith($root + '\', 'OrdinalIgnoreCase')) { throw 'The codes must not be kept inside the repository' }
$bin = "$root\plugins\rust-explorer\src\codes.bin"
$alphabet = '0123456789ABCDEFGHJKMNPQRSTVWXYZ' # 32 characters: a random byte modulo 32 is even
$hashes = New-Object 'System.Collections.Generic.HashSet[string]'
if (Test-Path $bin) {
    $b = [IO.File]::ReadAllBytes($bin)
    for ($i = 0; $i -lt $b.Length; $i += 12) { [void]$hashes.Add([BitConverter]::ToString($b, $i, 12).Replace('-', '')) }
}
$rng = [Security.Cryptography.RandomNumberGenerator]::Create()
$sha = [Security.Cryptography.SHA256]::Create()
$bytes = New-Object byte[] 20
$codes = New-Object 'System.Collections.Generic.List[string]'
while ($codes.Count -lt $Count) {
    $rng.GetBytes($bytes)
    $c = -join ($bytes | ForEach-Object { $alphabet[$_ -band 31] })
    $h = [BitConverter]::ToString($sha.ComputeHash([Text.Encoding]::ASCII.GetBytes("WinRust Commander $c")), 0, 12).Replace('-', '')
    if ($hashes.Add($h)) { $codes.Add(($c -replace '(.{5})(?=.)', '$1-')) }
}
# the codes first: hashes without their codes would be useless
New-Item -ItemType Directory -Force $Out | Out-Null
$n = @(Get-ChildItem $Out -Filter 'codes-*.txt').Count
for ($i = 0; $i -lt $Count; $i += $PerFile) {
    $n++
    $f = Join-Path $Out ('codes-{0:000}.txt' -f $n)
    if (Test-Path $f) { throw "$f exists" }
    [IO.File]::WriteAllLines($f, $codes.GetRange($i, [Math]::Min($PerFile, $Count - $i)))
}
$sorted = [string[]]@($hashes); [Array]::Sort($sorted, [StringComparer]::Ordinal)
$all = New-Object byte[] ($sorted.Length * 12)
for ($i = 0; $i -lt $sorted.Length; $i++) { for ($j = 0; $j -lt 12; $j++) { $all[$i * 12 + $j] = [Convert]::ToByte($sorted[$i].Substring($j * 2, 2), 16) } }
[IO.File]::WriteAllBytes($bin, $all)
"$Count new codes in $Out, $($sorted.Length) hashes in codes.bin"
