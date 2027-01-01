# Post only to this fixture. Query native icon centers in the test build.
param($Lab,$Rows,$Prepared)
$ErrorActionPreference='Stop'
$localRoot=Join-Path $Lab 'Personal'
$publicRoot=Join-Path $Lab 'Public'
$reference=Join-Path $Lab 'Reference'
$dest=Join-Path $localRoot 'Target'
$blocked=Join-Path $publicRoot 'Shared'
foreach($p in $localRoot,$publicRoot,$reference){$null=[IO.Directory]::CreateDirectory($p)}
$names='Alpha.bin','Beta.bin'
$bytes=@{}
foreach($i in 0,1){
    $p=if($i){$publicRoot}else{$localRoot}
    $data=[IO.File]::ReadAllBytes((Join-Path $Prepared ('item'+($i+1)+'.bin')))
    $bytes[$names[$i]]=[Convert]::ToBase64String($data)
    foreach($rootPath in $p,$reference){[IO.File]::WriteAllBytes((Join-Path $rootPath $names[$i]),$data)}
}
function Test-DropBytes {
    try{
        if([IO.Directory]::GetFileSystemEntries($dest).Length -ne 2){return $false}
        foreach($name in $names){
            if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $dest $name))) -cne $bytes[$name]){return $false}
        }
        return $true
    }catch [IO.IOException]{return $false}
}
function Post-Grid($event,$flags,$point){
    if(![Nav]::PostMessage($grid,$event,[intptr]$flags,[intptr]$point)){throw 'Grid event failed'}
}
function Icon-Point([int]$row,$name){
    if([Nav]::RowName($grid,($row+1)) -cne $name){throw "Unexpected icon $row"}
    $prop='Lacksan.Grid.Point'
    if(![Nav]::SetProp($frames.Rust,$prop,[intptr](-1))){throw 'Point reset failed'}
    Post-Grid 0x8086 $row 0
    $watch=[Diagnostics.Stopwatch]::StartNew()
    do{
        $pt=[Nav]::GetProp($frames.Rust,$prop)
        if($pt.ToInt64() -gt 0){return $pt}
        [Threading.Thread]::Sleep(1)
    }while($watch.ElapsedMilliseconds -lt 3000)
    throw "Missing icon point $row"
}
function Hover-Target {
    Post-Grid 0x201 1 $startPoint
    Post-Grid 0x200 1 $targetPoint
    Wait-Status 'Release to copy'
    if([Nav]::List($grid,0x102c,[intptr]3,[intptr]8).ToInt32() -ne 8){throw 'Missing drop highlight'}
}
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$Lab+'" --fixture-grid') -PassThru
try{
    $apps=@{Rust=$app}
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        [Threading.Thread]::Sleep(10)
        $app.Refresh()
        if($app.HasExited -or $limit.ElapsedMilliseconds -gt 8000){throw 'Grid drag preview unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $address=Await-Control $frames.Rust 12
    $lists=@{Rust=[Nav]::GetDlgItem($frames.Rust,15)}
    $grid=Await-Control $frames.Rust 14
    Await-View Rust $localRoot 2
    Send-Key $grid 36
    Wait-Selection $grid 0
    Send-GridChord $grid 0x43
    Wait-Status '1 ready to paste'
    Send-GridChord $grid 0x41
    Wait-Status '2 selected'
    foreach($p in $dest,$blocked){$null=[IO.Directory]::CreateDirectory($p)}
    Await-View Rust $localRoot 4
    Wait-Status '2 selected'
    $startPoint=Icon-Point 0 'Alpha.bin'
    $publicPoint=Icon-Point 2 'Shared'
    $targetPoint=Icon-Point 3 'Target'
    Post-Grid 0x201 1 $startPoint
    Post-Grid 0x200 1 $publicPoint
    Wait-Status 'Choose a personal folder'
    Post-Grid 0x202 0 $publicPoint
    Wait-Status 'Drop cancelled'
    Hover-Target
    Send-Key $grid 27
    Wait-Status 'Drop cancelled'
    if([IO.Directory]::GetFileSystemEntries($dest).Length -or [IO.Directory]::GetFileSystemEntries($blocked).Length -or
       [Nav]::List($grid,0x102c,[intptr]3,[intptr]8).ToInt32()){throw 'Cancellation or public drop changed state'}

    # Same destination, same bytes. Move each completed pair away outside timing.
    $shell=New-Object -ComObject Shell.Application
    $items=$shell.NameSpace($reference).Items()
    $folder=$shell.NameSpace($dest)
    if($items.Count -ne 2){throw 'Reference count'}
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            $status='failed'
            $timer=[Diagnostics.Stopwatch]::new()
            try{
                if($side -eq 'Rust'){Hover-Target}
                $timer.Start()
                if($side -eq 'Rust'){Post-Grid 0x202 0 $targetPoint}
                else{$folder.CopyHere($items,0x414)}
                while(!(Test-DropBytes)){
                    if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Drop parity timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                $timer.Stop()
                if($side -eq 'Rust'){Wait-Status '2 copied'}
                if([Nav]::List($grid,0x102c,[intptr]3,[intptr]8).ToInt32()){throw 'Drop highlight retained'}
                foreach($name in $names){[IO.File]::Move((Join-Path $dest $name),(Join-Path $Lab "$trial-$side-$name"))}
                $status='ok'
            }finally{
                $timer.Stop()
                $Rows.Add([pscustomobject]@{operation='GridDrop';variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    $null=[Runtime.InteropServices.Marshal]::ReleaseComObject($folder)
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq 'GridDrop' -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete drop pairs'}
        Write-Host "DRAG $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
    Hover-Target
    Post-Grid 0x202 0 $targetPoint
    Wait-Status '2 copied'
    Hover-Target
    Post-Grid 0x202 0 $targetPoint
    Answer-Conflict 7
    Wait-Status '0 copied, 2 skipped'
    if(!(Test-DropBytes)){throw 'Conflict changed payload'}
    Send-GridChord $grid 0x5a
    Wait-Status 'Copy undone'
    Await-View Rust $localRoot 5
    if([IO.Directory]::GetFileSystemEntries($dest).Length){throw 'Incomplete drop undo'}
    $park=Join-Path $Lab 'Original'
    [IO.Directory]::Move($dest,$park)
    $null=[IO.Directory]::CreateDirectory($dest)
    Send-GridChord $grid 0x59
    Wait-Status 'Folder changed'
    if([IO.Directory]::GetFileSystemEntries($dest).Length){throw 'Replacement received redo'}
    [IO.Directory]::Move($dest,(Join-Path $Lab 'Replacement'))
    [IO.Directory]::Move($park,$dest)
    Send-GridChord $grid 0x59
    Wait-Status 'Copy restored'
    if(!(Test-DropBytes)){throw 'Drop redo bytes'}
    & "$PSScriptRoot/grid-scroll-test.ps1" -Rows $Rows
    $out=Join-Path $localRoot 'Shelf'
    $null=[IO.Directory]::CreateDirectory($out)
    Visit-Transfer $out 0
    Send-GridChord $lists.Rust 0x56
    Wait-Status '1 copied'
    Await-View Rust $out 1
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $out 'Alpha.bin'))) -cne $bytes['Alpha.bin']){throw 'Drag replaced private shelf'}
    Write-Host 'DRAG PASS highlight, public refusal, Escape, mixed copy, skip, undo, replacement refusal, redo and shelf'
}finally{Close-Host $app}

& "$PSScriptRoot/grid-peer-test.ps1" -Base (Join-Path $Lab 'Peer') -Rows $Rows
