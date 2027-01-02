# Only inside the hosted copy suite. Private commands never use the system clipboard.
param($Fixture,$Rows)
$ErrorActionPreference='Stop'
if($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted'){return}
function Move-Key([int]$key){
    if(![Nav]::PostMessage($lists.Rust,0x8085,[intptr]$key,[intptr]1)){throw 'Move command delivery failed'}
}
function Cut-Row($leaf){
    $row=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$leaf)
    [Nav]::SelectFile($lists.Rust,$row)
    Move-Key 0x58
    Wait-Status '1 ready to move'
}
function Assert-Moved($from,$to){
    if([IO.File]::Exists($from) -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($to)) -cne $payload){
        throw 'Move name or byte mismatch'
    }
}
$src=Join-Path $Fixture 'Source'
$dst=Join-Path $Fixture 'Destination'
$held=Join-Path $Fixture 'HoldMove'
foreach($dir in $src,$dst,$held){$null=[IO.Directory]::CreateDirectory($dir)}
$leaf=([string][char]0x8cc7)+[char]0x6599+' move.bin'
$payload=$expected['item1.bin']
$data=[Convert]::FromBase64String($payload)
$original=Join-Path $src $leaf
$target=Join-Path $dst $leaf
[IO.File]::WriteAllBytes($original,$data)
[IO.File]::WriteAllText($target,'occupied')
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$Fixture+'" --private-move') -PassThru
try{
    $apps=@{Rust=$app}
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        Start-Sleep -Milliseconds 10
        $app.Refresh()
        if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Move preview unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $lists=@{Rust=(Await-Control $frames.Rust 15)}
    $address=Await-Control $frames.Rust 12
    Await-View Rust $Fixture 3
    [Nav]::SelectFile($lists.Rust,[intptr]::Zero)
    Move-Key 0x58
    Wait-Status 'Select one file'
    Visit-Transfer $src 1
    Cut-Row $leaf
    Move-Key 0x56
    Wait-Status 'Choose another folder'
    Visit-Transfer $dst 1
    Move-Key 0x56
    Wait-Status 'Name exists'
    if([IO.File]::ReadAllText($target) -cne 'occupied' -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($original)) -cne $payload){throw 'Move collision altered files'}
    [IO.File]::Move($target,(Join-Path $Fixture 'reserved'))
    Await-View Rust $dst 0
    Move-Key 0x56
    Wait-Status 'File moved'
    Wait-Renamed $dst $leaf 1 $true
    Assert-Moved $original $target
    # Replace the original parent, then restore it. Undo must retain its record.
    $parked=Join-Path $Fixture 'Parked'
    [IO.Directory]::Move($src,$parked)
    $null=[IO.Directory]::CreateDirectory($src)
    Move-Key 0x5a
    Wait-Status 'Folder changed'
    Assert-Moved $original $target
    [IO.Directory]::Move($src,(Join-Path $Fixture 'Replacement'))
    [IO.Directory]::Move($parked,$src)
    [IO.File]::WriteAllText($original,'occupied')
    Move-Key 0x5a
    Wait-Status 'Name exists'
    if([IO.File]::ReadAllText($original) -cne 'occupied'){throw 'Undo changed collision'}
    [IO.File]::Move($original,(Join-Path $Fixture 'other'))
    Move-Key 0x5a
    Wait-Status 'Move undone'
    Await-View Rust $dst 0
    Assert-Moved $target $original
    Move-Key 0x59
    Wait-Status 'Move redone'
    Wait-Renamed $dst $leaf 1 $true
    Assert-Moved $original $target
    Write-Host 'MOVE PASS Unicode, same folder, exclusive collision retry, parent replacement, undo, redo and selection'
    # Hold the worker after validation, before the atomic handle rename.
    Cut-Row $leaf
    Visit-Transfer $held 0
    Move-Key 0x56
    try{
        Wait-Probe 21
        Send-Key $lists.Rust 27
        Wait-Status 'Cut cancelled'
    }finally{
        if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]21)){throw 'Move release failed'}
    }
    Wait-Probe 31
    Assert-Moved (Join-Path $held $leaf) $target
    Visit-Transfer $dst 1
    Cut-Row $leaf
    Visit-Transfer $src 0
    $saved=Join-Path $Fixture 'Saved'
    [IO.File]::Move($target,$saved)
    [IO.File]::WriteAllBytes($target,$data)
    Move-Key 0x56
    Wait-Status 'Source changed'
    Assert-Moved $original $target
    Assert-Moved $original $saved
    Send-Key $lists.Rust 27
    Wait-Status 'Cut cancelled'
    Move-Key 0x56
    Wait-Status 'Select items first'
    Write-Host 'MOVE PASS Escape at commit gate, identical-byte replacement rejected, no fallback paste'

    $shell=New-Object -ComObject Shell.Application
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            $inputDir=Join-Path $Fixture "In-$side-$trial"
            $outputDir=Join-Path $Fixture "Out-$side-$trial"
            $null=[IO.Directory]::CreateDirectory($inputDir)
            $null=[IO.Directory]::CreateDirectory($outputDir)
            $from=Join-Path $inputDir $leaf
            $to=Join-Path $outputDir $leaf
            [IO.File]::WriteAllBytes($from,$data)
            $clock=[Diagnostics.Stopwatch]::new()
            $status='setup-failed'
            try{
                Visit-Transfer $inputDir 1
                if($side -eq 'Rust'){Cut-Row $leaf}
                Visit-Transfer $outputDir 0
                $folder=$shell.NameSpace($outputDir)
                $status='failed'
                $clock.Start()
                if($side -eq 'Rust'){Move-Key 0x56}else{$folder.MoveHere($from,0x414)}
                while($true){
                    try{
                        if(![IO.File]::Exists($from) -and [IO.File]::Exists($to)){
                            Assert-Moved $from $to
                            break
                        }
                    }catch [IO.IOException]{}
                    if($clock.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Move timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                $clock.Stop()
                if($side -eq 'Rust'){Wait-Status 'File moved'}
                Await-View Rust $outputDir 1
                if([IO.Directory]::GetFileSystemEntries($inputDir).Length -or [IO.Path]::GetFileName([IO.Directory]::GetFiles($outputDir)[0]) -cne $leaf){throw 'Move entry parity'}
                $status='ok'
            }finally{
                $Rows.Add([pscustomobject]@{operation='PrivateMove';variant=$side;trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq 'PrivateMove' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete move pairs'}
        Write-Host "MOVE $side 4096 bytes n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}finally{Close-Host $app}
