# Run only in the disposable Windows suite, with messages scoped to our preview.
param($Fixture,$Rows,[switch]$Journal)
$ErrorActionPreference='Stop'
if($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted'){return}

$flag=if($Journal){'--journal-batch'}else{'--private-batch'}
$metric=if($Journal){'JournalMove'}else{'BatchMove'}
$intentPath=Join-Path $Fixture '.lacksan-move-v1'
function Invoke-Recovery([int]$code){
    $worker=[Diagnostics.Process]::Start("$PSScriptRoot\desktop.exe",'--recover-batch "'+$Fixture+'"')
    try{
        if(!$worker.WaitForExit(5000)){throw 'Recovery command timeout'}
        if($worker.ExitCode -ne $code){throw "Recovery exit $($worker.ExitCode), expected $code"}
        if([IO.File]::Exists($intentPath) -ne ($code -in 3,4)){throw "Unexpected journal state after $code"}
    }finally{
        if(!$worker.HasExited){$worker.Kill();$worker.WaitForExit()}
    }
}
function Test-InterruptedMove {
    $src=Join-Path $Fixture 'BeforeCrash'
    $dst=Join-Path $Fixture 'CrashMove'
    New-MixedPair $src $dst
    Select-Batch $src
    Visit-Transfer $dst 0
    Move-Key 0x56
    Wait-Probe 24
    Invoke-Recovery 3
    if([IO.Directory]::GetFileSystemEntries($dst).Length -ne 1){throw 'Expected one published root'}
    # Terminate only the held test process created below. The release gate
    # stays closed, so its ordinary rollback path cannot run.
    $app.Kill()
    if(!$app.WaitForExit(5000)){throw 'Held preview exit timeout'}
    $saved=[IO.File]::ReadAllBytes($intentPath)
    $bad=$saved.Clone()
    $bad[0]=$bad[0] -bxor 1
    [IO.File]::WriteAllBytes($intentPath,$bad)
    Invoke-Recovery 3
    [IO.File]::WriteAllBytes($intentPath,$saved)
    $parked=Join-Path $Fixture 'ParkedParent'
    [IO.Directory]::Move($src,$parked)
    $null=[IO.Directory]::CreateDirectory($src)
    Invoke-Recovery 4
    if([IO.Directory]::GetFileSystemEntries($src).Length -or
       [IO.Directory]::GetFileSystemEntries($dst).Length -ne 1){throw 'Modified replacement parent or lost root'}
    [IO.Directory]::Move($src,(Join-Path $Fixture 'ReplacementParent'))
    [IO.Directory]::Move($parked,$src)
    Invoke-Recovery 0
    Invoke-Recovery 2
    if(!(Test-MixedPair $dst $src)){throw 'Crash recovery parity'}
    Write-Host 'RECOVER PASS active lock, killed preview, corrupt journal, parent substitution, restored mixed tree and repeat'
}
function Move-Key([int]$key){
    if(![Nav]::PostMessage($lists.Rust,0x8085,[intptr]$key,[intptr]1)){throw 'Batch command delivery failed'}
}
function Select-Batch($dir,[int]$count=2){
    Visit-Transfer $dir $count
    $null=[Nav]::List($lists.Rust,0x19b,[intptr]1,[intptr](($count-1) -shl 16))
    if([Nav]::List($lists.Rust,0x190,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne $count){throw 'Wrong batch count'}
    Move-Key 0x58
    if($count -gt 32){Wait-Status 'Select 1 to 32 items'}else{Wait-Status 'Selection ready to move'}
}
function New-MixedPair($src,$dst){
    foreach($dir in $dst,(Join-Path $src 'Pack\Empty'),(Join-Path $src 'Pack\Deep')){
        $null=[IO.Directory]::CreateDirectory($dir)
    }
    [IO.File]::WriteAllBytes((Join-Path $src 'Pack\Deep\item1.bin'),$one)
    [IO.File]::WriteAllBytes((Join-Path $src 'item2.bin'),$two)
}
function Test-MixedPair($from,$to){
    if([IO.Directory]::GetFileSystemEntries($from).Length){return $false}
    $all=[IO.Directory]::GetFileSystemEntries($to,'*',[IO.SearchOption]::AllDirectories)
    if($all.Length -ne 5){return $false}
    foreach($name in 'Pack','Pack\Deep','Pack\Empty','Pack\Deep\item1.bin','item2.bin'){
        if($all -cnotcontains (Join-Path $to $name)){return $false}
    }
    return ([IO.Directory]::Exists((Join-Path $to 'Pack\Empty')) -and
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $to 'Pack\Deep\item1.bin'))) -ceq $expected['item1.bin'] -and
        [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $to 'item2.bin'))) -ceq $expected['item2.bin'])
}
function Assert-BatchView($dir){
    Await-View Rust $dir 2
    $wait=[Diagnostics.Stopwatch]::StartNew()
    do{
        try{Assert-Marked @('Pack','item2.bin');return}catch{
            if($wait.ElapsedMilliseconds -gt 3000){throw}
            [Threading.Thread]::Sleep(1)
        }
    }while($true)
}
function Test-LateCollision($name,[int]$gate,[bool]$split){
    $src=Join-Path $Fixture "Input-$name"
    $dst=Join-Path $Fixture $name
    foreach($dir in $src,$dst){$null=[IO.Directory]::CreateDirectory($dir)}
    [IO.File]::WriteAllBytes((Join-Path $src 'item1.bin'),$one)
    [IO.File]::WriteAllBytes((Join-Path $src 'item2.bin'),$two)
    Select-Batch $src
    Visit-Transfer $dst 0
    Move-Key 0x56
    try{
        Wait-Probe $gate
        $left=[IO.Directory]::GetFiles($src)
        $right=[IO.Directory]::GetFiles($dst)
        if($left.Length -ne 1 -or $right.Length -ne 1){throw 'Gate missed first move'}
        $second=[IO.Path]::GetFileName($left[0])
        $first=[IO.Path]::GetFileName($right[0])
        $block=Join-Path $dst $second
        [IO.File]::WriteAllText($block,'winner')
        if($split){[IO.File]::WriteAllText((Join-Path $src $first),'other')}
    }finally{
        if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]$gate)){throw 'Batch release failed'}
    }
    if($split){
        Wait-Status 'Move incomplete - inspect folders'
        if([IO.File]::ReadAllText((Join-Path $src $first)) -cne 'other'){throw 'Rollback overwrote competitor'}
        Move-Key 0x56
        Wait-Status 'Select items first'
        Move-Key 0x5a
        Wait-Status 'Nothing to undo'
    }else{
        Wait-Status 'Name exists'
        if([IO.Directory]::GetFileSystemEntries($dst).Length -ne 1){throw 'Rollback left moved entry'}
    }
    $firstDir=if($split){$dst}else{$src}
    if([IO.File]::ReadAllText($block) -cne 'winner' -or
       [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $firstDir $first))) -cne $expected[$first] -or
       [Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $src $second))) -cne $expected[$second]){
        throw 'Late collision lost data'
    }
    if(!$split){
        [IO.File]::Move($block,(Join-Path $Fixture 'Reserved'))
        Await-View Rust $dst 0
        Move-Key 0x56
        Wait-Status 'Selection moved'
        Await-View Rust $dst 2
        if([IO.Directory]::GetFileSystemEntries($src).Length){throw 'Retry left original entries'}
    }
    if($Journal -and $split){
        Invoke-Recovery 4
        $other=Join-Path $src $first
        if([IO.File]::ReadAllText($other) -cne 'other'){throw 'Competing source changed'}
        [IO.File]::Move($other,(Join-Path $Fixture 'SourceCompetitor'))
        Invoke-Recovery 0
        foreach($entry in $first,$second){
            if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $src $entry))) -cne $expected[$entry]){
                throw 'Recovery byte mismatch'
            }
        }
        if([IO.Directory]::GetFiles($dst).Length -ne 1 -or [IO.File]::ReadAllText($block) -cne 'winner'){
            throw 'Recovery changed competitor'
        }
        Write-Host 'RECOVER PASS blocked rollback refused, retried and preserved competing names'
    }
    Write-Host "BATCH MOVE PASS $name preserved originals and competing entries"
}

$one=[Convert]::FromBase64String($expected['item1.bin'])
$two=[Convert]::FromBase64String($expected['item2.bin'])
$src=Join-Path $Fixture 'Mixed'
$dst=Join-Path $Fixture 'Out'
New-MixedPair $src $dst
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$Fixture+'" '+$flag) -PassThru
try{
    $apps=@{Rust=$app}
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        Start-Sleep -Milliseconds 10
        $app.Refresh()
        if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Batch preview unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $lists=@{Rust=(Await-Control $frames.Rust 15)}
    $address=Await-Control $frames.Rust 12
    Await-View Rust $Fixture 2
    Select-Batch $src
    Visit-Transfer (Join-Path $src 'Pack\Empty') 0
    Move-Key 0x56
    Wait-Status 'Choose outside selection'
    Visit-Transfer $dst 0
    Move-Key 0x56
    Wait-Status 'Selection moved'
    Assert-BatchView $dst
    if(!(Test-MixedPair $src $dst)){throw 'Mixed move parity'}
    Move-Key 0x5a
    Wait-Status 'Move undone'
    Await-View Rust $dst 0
    if(!(Test-MixedPair $dst $src)){throw 'Mixed undo parity'}
    Move-Key 0x59
    Wait-Status 'Move redone'
    Assert-BatchView $dst
    if(!(Test-MixedPair $src $dst)){throw 'Mixed redo parity'}
    $large=Join-Path $Fixture 'Oversized'
    $null=[IO.Directory]::CreateDirectory($large)
    foreach($i in 1..33){[IO.File]::WriteAllBytes((Join-Path $large "$i.bin"),$one)}
    Select-Batch $large 33
    Move-Key 0x56
    Wait-Status 'Select items first'
    Write-Host 'BATCH MOVE PASS mixed undo/redo, selection, descendant refusal and 33-root rejection'
    Test-LateCollision 'RaceMove' 22 $false
    Test-LateCollision 'SplitMove' 23 $true

    $shell=New-Object -ComObject Shell.Application
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            $src=Join-Path $Fixture "In-$side-$trial"
            $dst=Join-Path $Fixture "Out-$side-$trial"
            $clock=[Diagnostics.Stopwatch]::new()
            $status='setup-failed'
            try{
                New-MixedPair $src $dst
                if($side -eq 'Rust'){
                    Select-Batch $src
                }else{
                    Visit-Transfer $src 2
                    $items=$shell.NameSpace($src).Items()
                    if($items.Count -ne 2){throw 'Batch reference count'}
                    $folder=$shell.NameSpace($dst)
                }
                Visit-Transfer $dst 0
                $status='failed'
                $clock.Start()
                if($side -eq 'Rust'){Move-Key 0x56}else{$folder.MoveHere($items,0x414)}
                while($true){
                    try{if(Test-MixedPair $src $dst){break}}catch [IO.IOException]{}
                    if($clock.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Batch move timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                $clock.Stop()
                if($side -eq 'Rust'){Wait-Status 'Selection moved';Assert-BatchView $dst}
                else{Await-View Rust $dst 2}
                if($Journal -and [IO.File]::Exists($intentPath)){throw 'Stale intent after move'}
                $status='ok'
            }finally{
                $Rows.Add([pscustomobject]@{operation=$metric;variant=$side;trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq $metric -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete batch move pairs'}
        Write-Host "BATCH MOVE $metric $side 2 roots 8192 bytes n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
    if($Journal){Test-InterruptedMove}
}finally{Close-Host $app}
