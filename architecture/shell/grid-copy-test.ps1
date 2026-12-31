# Private preview only. The Shell reference uses the same eight names and
# bytes prepared in one folder so both sides issue one paste command.
param($Base,$Rows,$Prepared)
$ErrorActionPreference='Stop'
$personal=Join-Path $Base 'Personal'
$shared=Join-Path $Base 'Public'
$fixture=Join-Path $personal 'Output'
foreach($dir in $personal,$shared){$null=[IO.Directory]::CreateDirectory($dir)}
foreach($i in 1..8){
    $dir=if($i%2){$personal}else{$shared}
    $name="item$i.bin"
    [IO.File]::Copy((Join-Path $Prepared $name),(Join-Path $dir $name))
}
$hidden=Join-Path $shared 'ITEM1.bin'
[IO.File]::WriteAllText($hidden,'hidden')

function Send-GridChord($control,[int]$key){
    if(![Nav]::PostMessage($control,0x8085,[intptr]$key,[intptr]1)){throw 'Grid chord delivery failed'}
}
function Check-TreeCopy($dir){
    if([IO.File]::ReadAllText((Join-Path $dir 'leaf')) -cne 'public' -or
       ![IO.Directory]::Exists((Join-Path $dir 'Empty'))){throw 'Public folder payload changed'}
}
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$Base+'" --fixture-grid') -PassThru
try{
    $apps=@{Rust=$app}
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        [Threading.Thread]::Sleep(10)
        $app.Refresh()
        if($app.HasExited -or $limit.ElapsedMilliseconds -gt 8000){throw 'Grid copy preview unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $address=Await-Control $frames.Rust 12
    $lists=@{Rust=[Nav]::GetDlgItem($frames.Rust,15)}
    $grid=Await-Control $frames.Rust 14
    Await-View Rust $personal 8
    Send-GridChord $grid 0x41
    Wait-Status '8 selected'
    Send-Key $grid 27
    Wait-Status '8 items'
    Send-GridChord $grid 0x41
    Wait-Status '8 selected'

    # Add a ninth icon after Select All. Only the original eight may transfer.
    $tree=Join-Path $shared 'zzTree'
    $null=[IO.Directory]::CreateDirectory((Join-Path $tree 'Empty'))
    [IO.File]::WriteAllText((Join-Path $tree 'leaf'),'public')
    Await-View Rust $personal 9
    Wait-Status '8 selected'
    if([Nav]::List($grid,0x102c,[intptr]8,[intptr]2).ToInt32() -ne 0){throw 'New icon selected'}
    Send-GridChord $grid 0x43
    Wait-Status '8 ready to paste'
    Visit-Transfer $shared 6
    Send-GridChord $lists.Rust 0x56
    Wait-Status 'Copy failed'
    $null=[IO.Directory]::CreateDirectory($fixture)
    Measure-Copy 'GridCopy' $Prepared 8

    # Verify that one undo covers the whole mixed selection and a redo
    # restores all eight destination paths, including the personal winner.
    $out=Join-Path $fixture 'Batch'
    $null=[IO.Directory]::CreateDirectory($out)
    Visit-Transfer $out 0
    Send-GridChord $lists.Rust 0x56
    Wait-Status '8 copied'
    Await-View Rust $out 8
    if(!(Test-Bytes $out)){throw 'Mixed source bytes'}
    Send-GridChord $lists.Rust 0x5a
    Wait-Status 'Copy undone'
    Await-View Rust $out 0
    if([IO.Directory]::GetFileSystemEntries($out).Length){throw 'Partial mixed undo'}
    Send-GridChord $lists.Rust 0x59
    Wait-Status 'Copy restored'
    Await-View Rust $out 8
    Assert-Marked @($expected.Keys)
    if(!(Test-Bytes $out)){throw 'Mixed source redo bytes'}

    # Undo reserves a recovery directory inside Personal. Count the actual
    # personal entries plus the four public files and one public folder.
    $total=[IO.Directory]::GetFileSystemEntries($personal).Length+5
    Visit-Transfer $personal $total
    Send-Key $grid 35
    Wait-Selection $grid ($total-1)
    if([Nav]::RowName($grid,$total) -cne 'zzTree'){throw 'Wrong public folder selected'}
    Send-GridChord $grid 0x43
    Wait-Status '1 ready to paste'
    $out=Join-Path $fixture 'Folder'
    $null=[IO.Directory]::CreateDirectory($out)
    Visit-Transfer $out 0
    Send-GridChord $lists.Rust 0x56
    Wait-Status '1 copied'
    Await-View Rust $out 1
    Check-TreeCopy (Join-Path $out 'zzTree')
    Send-GridChord $lists.Rust 0x5a
    Wait-Status 'Copy undone'
    Await-View Rust $out 0
    Send-GridChord $lists.Rust 0x59
    Wait-Status 'Copy restored'
    Await-View Rust $out 1
    Check-TreeCopy (Join-Path $out 'zzTree')
    Check-TreeCopy $tree
    if([IO.Directory]::GetFileSystemEntries($shared).Length -ne 6 -or
       [IO.File]::ReadAllText($hidden) -cne 'hidden'){throw 'Shared root changed'}
    foreach($i in 1..8){
        $dir=if($i%2){$personal}else{$shared}
        $bytes=[IO.File]::ReadAllBytes((Join-Path $dir "item$i.bin"))
        if([Convert]::ToBase64String($bytes) -cne $expected["item$i.bin"]){throw 'Source changed'}
    }
    Write-Host 'GRID PASS select all, Escape, live insertion, shadow, mixed copy, public write refusal, folder, undo and redo'
}finally{Close-Host $app}
& "$PSScriptRoot/grid-drag-test.ps1" -Lab (Join-Path $Base "DragLab") -Rows $Rows -Prepared $Prepared
