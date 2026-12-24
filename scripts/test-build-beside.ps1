# Test branches only (test-build.yml): installs the released Stash (released/) and the test build (test-build/), runs both, and
# checks that the test build is an app of its own and that the released one's library stays as it was.
$ErrorActionPreference = 'Stop'
$local = $env:LOCALAPPDATA
$stash = Join-Path $local 'Stash'
$test = Join-Path $local 'Stash Test'

function Check($what, $ok) {
    if (-not $ok) { throw "NOT SO: $what" }
    Write-Host "ok: $what"
}
function Install($folder) {
    $setup = (Get-ChildItem $folder -Filter '*-setup.exe' | Select-Object -First 1).FullName
    $p = Start-Process $setup -ArgumentList '/S' -PassThru -Wait
    Check "$(Split-Path $setup -Leaf) installed" ($p.ExitCode -eq 0)
}
function Start-App($exe, $seconds) {
    $p = Start-Process $exe -PassThru
    Start-Sleep -Seconds $seconds
    $p.Refresh()
    Check "$(Split-Path $exe -Leaf) is still running after $seconds s" (-not $p.HasExited)
    $p
}
# Only what this script started, by its own id.
function Stop-App($p) {
    Stop-Process -Id $p.Id -Force
    $p.WaitForExit()
    Start-Sleep -Seconds 2
}
function Prints($folder) {
    Get-ChildItem $folder -Recurse -File | Sort-Object FullName | ForEach-Object { "$((Get-FileHash $_.FullName -Algorithm SHA256).Hash) $($_.FullName)" }
}
function Picture($name) {
    try {
        Add-Type -AssemblyName System.Windows.Forms, System.Drawing
        $b = [System.Windows.Forms.SystemInformation]::VirtualScreen
        $bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
        [System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen($b.Location, [System.Drawing.Point]::Empty, $b.Size)
        $bmp.Save((Join-Path (Get-Location) "beside-$name.png"))
    } catch { Write-Host "no picture: $_" }
}

Install 'released'
$app = Join-Path $stash 'stash-desktop.exe'
Check 'the released app is in its folder' (Test-Path $app)
$p = Start-App $app 25
Picture 'released'
Stop-App $p
Check "it made its library" (Test-Path (Join-Path $stash 'library.db'))

# 1. With Stash open, installing and starting the test build leaves it open.
$p = Start-App $app 15
Install 'test-build'
$testApp = Join-Path $test 'stash-test.exe'
Check 'the test build is in a folder of its own' (Test-Path $testApp)
$p.Refresh()
Check 'the released app ran on through the install' (-not $p.HasExited)
$t = Start-App $testApp 25
$p.Refresh()
Check 'both run at once' (-not $p.HasExited -and -not $t.HasExited)
Picture 'both'
Check 'the test build has a library of its own' (Test-Path (Join-Path $test 'library.db'))
Check 'and window settings of its own' (Test-Path (Join-Path $local 'app.stashfm.desktop.test'))
Stop-App $t
Stop-App $p

# 2. With Stash closed, a run of the test build changes no file of it.
$before = Prints $stash
$t = Start-App $testApp 25
Stop-App $t
Check "no file of the released app's changed" (-not (Compare-Object $before (Prints $stash)))

# 3. Nor does removing the test build.
$u = Start-Process (Join-Path $test 'uninstall.exe') -ArgumentList '/S' -PassThru -Wait
Start-Sleep -Seconds 8
Check 'the test build is gone' (-not (Test-Path $testApp))
Check "and still no file of the released app's changed" (-not (Compare-Object $before (Prints $stash)))
$p = Start-App $app 10
Stop-App $p
Write-Host 'Stash and Stash Test live side by side.'
