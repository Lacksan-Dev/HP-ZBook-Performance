# Dot-sourced by clipboard-test.ps1 inside its hosted-only clipboard lease.
if($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or !$owned){return}
function Choose-Export($name){
    $row=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name)
    if($row.ToInt32() -lt 0){throw 'Missing export row'}
    [Nav]::SelectFile($lists.Rust,$row)
    Assert-Selection $name
}
function Read-Export([string[]]$paths){
    $list=[System.Windows.Forms.Clipboard]::GetFileDropList()
    if($list.Count -ne $paths.Length){throw 'Export count mismatch'}
    foreach($path in $paths){if(!$list.Contains($path)){throw 'Export path mismatch'}}
    $script:owned=[ClipProbe]::GetClipboardSequenceNumber()
}
function Measure-Export($path){
    $item=$shell.NameSpace($source).ParseName([IO.Path]::GetFileName($path))
    if(!$item){throw 'Missing Shell source'}
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            # Use a different sentinel and require a new sequence every time.
            Publish-Files @($first)
            $previous=$script:owned
            $status='failed'
            $clock=[Diagnostics.Stopwatch]::StartNew()
            try{
                if($side -eq 'Rust'){Send-Transfer 0x8088}else{$item.InvokeVerb('copy')}
                while([ClipProbe]::GetClipboardSequenceNumber() -eq $previous){
                    if($clock.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Clipboard export timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                Read-Export @($path)
                $clock.Stop()
                if($side -eq 'Rust'){Wait-Status 'Files on clipboard'}
                $status='ok'
            }finally{
                $Rows.Add([pscustomobject]@{operation='ClipboardExport';variant=$side;trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq 'ClipboardExport' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete export pairs'}
        Write-Host "EXPORT $side Unicode path parity n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}
# Use an independent fixture so later copy suites see the original input.
$fixture=Join-Path $Base 'Exchange'
$source=Join-Path $fixture 'Input'
$held=Join-Path $fixture 'HeldCopy'
$target=Join-Path $fixture 'Target'
foreach($dir in $source,$held,$target){$null=[IO.Directory]::CreateDirectory($dir)}
foreach($name in $expected.Keys){[IO.File]::Copy((Join-Path $Prepared $name),(Join-Path $source $name))}
$first=Join-Path $source 'item1.bin'
[IO.File]::Copy($first,(Join-Path $held 'item1.bin'))
$shell=New-Object -ComObject Shell.Application
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$fixture+'" --clipboard-exchange') -PassThru
$apps=@{Rust=$app}
$timer=[Diagnostics.Stopwatch]::StartNew()
do{
    Start-Sleep -Milliseconds 10
    $app.Refresh()
    if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Clipboard exchange preview unavailable'}
}while($app.MainWindowHandle -eq [intptr]::Zero)
$frames=@{Rust=$app.MainWindowHandle}
$lists=@{Rust=(Await-Control $frames.Rust 15)}
$address=Await-Control $frames.Rust 12
Await-View Rust $fixture 3
Choose-Export 'Input'
Send-Transfer 0x8088
Wait-Status 'Check selected files'
if([ClipProbe]::GetClipboardSequenceNumber() -ne $owned){throw 'Rejected folder changed clipboard'}
Visit-Transfer $held 1
Choose-Export 'item1.bin'
Send-Transfer 0x8088
try{
    Wait-Probe 5
    Publish-Files @($first)
}finally{
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Export release failed'}
}
Wait-Status 'Clipboard changed'
if([ClipProbe]::GetClipboardSequenceNumber() -ne $owned){throw 'Export replaced newer data'}
Visit-Transfer $source 8
Choose-Export 'item1.bin'
Send-Transfer 0x301
Wait-Status '1 ready to paste'
$null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](7 -shl 16))
Send-Transfer 0x8088
Wait-Status 'Files on clipboard'
Read-Export ([IO.Directory]::GetFiles($source))
# Require the Windows Shell paste verb to consume the Rust clipboard data.
$folder=$shell.NameSpace($target)
$clock=[Diagnostics.Stopwatch]::StartNew()
$state='failed'
try{
    $folder.Self.InvokeVerb('paste')
    while(!(Test-Bytes $target)){
        if($clock.ElapsedMilliseconds -gt 8000){$state='timeout';throw 'Shell paste parity timeout'}
        [Threading.Thread]::Sleep(2)
    }
    $clock.Stop()
    if(!(Test-Bytes $source)){throw 'Shell paste changed sources'}
    $state='ok'
}finally{
    $Rows.Add([pscustomobject]@{operation='ClipboardShellPaste';variant='ShellCOM';trial=0;ms=$clock.Elapsed.TotalMilliseconds;status=$state})
}
# A shell consumer may publish a performed effect. Verify paths again.
Read-Export ([IO.Directory]::GetFiles($source))
Visit-Transfer $target 8
$private=Join-Path $fixture 'Private'
$null=[IO.Directory]::CreateDirectory($private)
Visit-Transfer $private 0
Send-Transfer 0x302
Wait-Status '1 copied'
Await-View Rust $private 1
if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $private 'item1.bin'))) -cne $expected['item1.bin']){throw 'Export altered private paste'}
Write-Host 'EXPORT PASS folder and stale refusal, Windows Shell paste, eight names and 32768 bytes, private shelf'
$sample=Join-Path $source $unicode
[IO.File]::Copy($first,$sample)
Visit-Transfer $source 9
Choose-Export $unicode
Measure-Export $sample
