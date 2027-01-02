# Real preview windows in one disposable process. Only fixture controls receive
# posted drag messages. Resolve points from native window geometry.
param($Base,$Rows)
$ErrorActionPreference='Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PeerGrid {
    [StructLayout(LayoutKind.Sequential)] struct Point { public int x,y; }
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] static extern IntPtr FindWindow(string cls,string title);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h,IntPtr z,int x,int y,int w,int height,uint flags);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h,[Out] int[] r);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr h,ref Point p);
    [DllImport("user32.dll")] static extern bool ScreenToClient(IntPtr h,ref Point p);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point p);
    [StructLayout(LayoutKind.Sequential)] struct ThreadInfo {
        public uint size,flags;
        public IntPtr active,focus,capture,menu,move,caret;
        public int left,top,right,bottom;
    }
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread,ref ThreadInfo info);
    public static IntPtr Focus(IntPtr frame) {
        uint process;
        uint thread=GetWindowThreadProcessId(frame,out process);
        ThreadInfo info=new ThreadInfo();
        info.size=(uint)Marshal.SizeOf(typeof(ThreadInfo));
        if(thread==0 || !GetGUIThreadInfo(thread,ref info))throw new Exception("Missing companion focus");
        return info.focus;
    }
    public static int Height(IntPtr list) {
        int[] rect=new int[4];
        if(!GetClientRect(list,rect))throw new Exception("Missing list geometry");
        return rect[3];
    }
    public static IntPtr Find(string path,int process) {
        IntPtr h=FindWindow(null,"Lacksan | "+path);
        uint pid;
        return h!=IntPtr.Zero && GetWindowThreadProcessId(h,out pid)!=0 && pid==process ? h : IntPtr.Zero;
    }
    public static void Arrange(IntPtr source,IntPtr target) {
        if(!SetWindowPos(target,IntPtr.Zero,260,10,720,480,16) ||
           !SetWindowPos(source,IntPtr.Zero,0,10,700,480,16))throw new Exception("Fixture layout failed");
    }
    public static int FirstRow(IntPtr list) {
        int[] rect=new int[4];
        if(!GetClientRect(list,rect))throw new Exception("Missing return list");
        return (4<<16) | (rect[2]-40);
    }
    public static int ReturnPoint(IntPtr grid,IntPtr list,int icon) {
        int[] rect=new int[4];
        if(!GetClientRect(grid,rect))throw new Exception("Missing return grid");
        Point p=icon==0 ? new Point{x=40,y=rect[3]-24} : new Point{x=icon&65535,y=icon>>16};
        if(!ClientToScreen(grid,ref p) || WindowFromPoint(p)!=grid || !ScreenToClient(list,ref p))
            throw new Exception("Return grid obscured");
        return (p.x&65535) | (p.y<<16);
    }
    public static int Map(IntPtr grid,IntPtr list,bool row) {
        int[] rect=new int[4];
        if(!GetClientRect(list,rect))throw new Exception("Missing receiver");
        Point p=new Point{x=rect[2]-40,y=row?4:rect[3]/2};
        if(!ClientToScreen(list,ref p) || WindowFromPoint(p)!=list || !ScreenToClient(grid,ref p))
            throw new Exception("Receiver obscured");
        return (p.x&65535) | (p.y<<16);
    }
}
'@
$personal=Join-Path $Base 'Personal'
$publicDir=Join-Path $Base 'Public'
$targetDir=Join-Path $personal 'HeldCopy'
$refused=Join-Path $publicDir 'Shared'
foreach($p in $targetDir,$refused){$null=[IO.Directory]::CreateDirectory($p)}
$src=Join-Path $personal 'Alpha.bin'
$dst=Join-Path $targetDir 'Alpha.bin'
[IO.File]::Copy((Join-Path $reference 'Alpha.bin'),$src)
[IO.File]::WriteAllText((Join-Path $targetDir 'Marker.txt'),'marker')
function Hover-Peer {
    Post-Grid 0x201 1 $origin
    Post-Grid 0x200 1 $blank
    Wait-Status 'Copy to open folder'
    if([Nav]::List($grid,0x102c,[intptr]1,[intptr]8).ToInt32() -ne 8){throw 'Companion highlight missing'}
}
function Test-PeerBytes {
    try{return [Convert]::ToBase64String([IO.File]::ReadAllBytes($dst)) -ceq $bytes['Alpha.bin']}
    catch [IO.IOException]{return $false}
}
function Wait-PeerCount([int]$n){
    $limit=[Diagnostics.Stopwatch]::StartNew()
    while(![Nav]::Ready($peer,$list,("Lacksan | "+$targetDir),$n)){
        if($limit.ElapsedMilliseconds -gt 6000){throw "Companion list count expected $n"}
        [Threading.Thread]::Sleep(5)
    }
}
function Wait-PeerLabel($window,$label){
    $frames=@{Rust=$window}
    Wait-Status $label
}
function Wait-PeerReveal([string[]]$names){
    $lists=@{Rust=$list}
    $clock=[Diagnostics.Stopwatch]::StartNew()
    do{
        $index=[Nav]::SendMessage($list,0x1a2,[intptr](-1),$names[0]).ToInt32()
        if($index -ge 0 -and
           [Nav]::List($list,0x190,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq $names.Length -and
           [Nav]::List($list,0x19f,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq $index -and
           [Nav]::List($list,0x19d,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq $index){
            $top=[Nav]::List($list,0x18e,[intptr]::Zero,[intptr]::Zero).ToInt32()
            $height=[Nav]::List($list,0x1a1,[intptr]::Zero,[intptr]::Zero).ToInt32()
            if($height -gt 0 -and $index -ge $top -and ($index-$top+1)*$height -le [PeerGrid]::Height($list)){
                Assert-Marked $names
                return
            }
        }
        if($clock.ElapsedMilliseconds -gt 5000){
            $state=foreach($message in 0x190,0x19f,0x19d,0x18e,0x1a1){
                [Nav]::List($list,$message,[intptr]::Zero,[intptr]::Zero).ToInt32()
            }
            throw "Reveal timeout for $names, row $index, count/caret/anchor/top/height $state, client $([PeerGrid]::Height($list))"
        }
        [Threading.Thread]::Sleep(1)
    }while($true)
}
function Measure-Peer($workload,$targetDir,$sourceRoot=$personal,$hover={Hover-Peer},$release={Post-Grid 0x202 0 $blank},
                      [int]$initialCount=1,$verifyReveal={Wait-PeerReveal @('Alpha.bin')}){
    $feedbackName=if($workload -eq 'GridKeys'){'GridKeyFeedback'}else{$workload+'Feedback'}
    $dst=Join-Path $targetDir 'Alpha.bin'
    $shell=New-Object -ComObject Shell.Application
    $item=$shell.NameSpace($sourceRoot).ParseName('Alpha.bin')
    $folder=$shell.NameSpace($targetDir)
    if(!$item -or !$folder){throw 'Missing Shell fixture'}
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ShellCOM'}else{'ShellCOM','Rust'}
        foreach($side in $order){
            $timer=[Diagnostics.Stopwatch]::new()
            $feedback=$side -eq 'Rust'
            $observed=[Diagnostics.Stopwatch]::new()
            $reveal=[Diagnostics.Stopwatch]::new()
            $status='failed'
            try{
                if($feedback){
                    if($workload -notin 'GridKeys','GridVirtualKeys','GridVirtualDrag'){
                        # Clear the prior label before posting another release.
                        Send-Key $list 36
                        Wait-PeerLabel $peer '1 item'
                    }
                    & $hover
                    $reveal.Start()
                    $observed.Start()
                }
                $timer.Start()
                if($side -eq 'Rust'){& $release}
                else{$folder.CopyHere($item,0x414)}
                while(!(Test-PeerBytes)){
                    if($timer.ElapsedMilliseconds -gt 5000){$status='timeout';throw "Peer byte timeout $side"}
                    [Threading.Thread]::Sleep(1)
                }
                $timer.Stop()
                if($feedback){
                    Wait-PeerLabel $peer '1 copied'
                    $observed.Stop()
                    & $verifyReveal
                    $reveal.Stop()
                }
                if($side -eq 'Rust'){Wait-Status '1 copied'}
                Wait-PeerCount ($initialCount+1)
                if([IO.Directory]::GetFileSystemEntries($targetDir).Length -ne ($initialCount+1)){throw 'Unexpected output'}
                [IO.File]::Move($dst,(Join-Path $Base "$workload-$side-$trial.bin"))
                Wait-PeerCount $initialCount
                $status='ok'
            }finally{
                $timer.Stop()
                if($feedback){
                    $observed.Stop()
                    $reveal.Stop()
                    $Rows.Add([pscustomobject]@{operation=($workload+'Reveal');variant=$side;trial=$trial;ms=$reveal.Elapsed.TotalMilliseconds;status=$status})
                    $Rows.Add([pscustomobject]@{operation=$feedbackName;variant=$side;trial=$trial;ms=$observed.Elapsed.TotalMilliseconds;status=$status})
                }
                $Rows.Add([pscustomobject]@{operation=$workload;variant=$side;trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    $null=[Runtime.InteropServices.Marshal]::ReleaseComObject($folder)
    $a=@($Rows|Where-Object {$_.operation -eq $feedbackName -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete destination feedback trials'}
    Write-Host "FEEDBACK $feedbackName Rust n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    $a=@($Rows|Where-Object {$_.operation -eq ($workload+'Reveal') -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Incomplete destination selection trials'}
    Write-Host "REVEAL $workload Rust n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    foreach($side in 'Rust','ShellCOM'){
        $a=@($Rows|Where-Object {$_.operation -eq $workload -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete peer pairs'}
        Write-Host "PEER $workload $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
}
function Enter-PeerFolder($name){
    $index=[Nav]::SendMessage($list,0x1a2,[intptr](-1),$name)
    if($index.ToInt32() -lt 0){throw "Missing companion folder $name"}
    [Nav]::SelectFile($list,$index)
    Send-Key $list 13
}
function Test-NestedPeer {
    $anchor=$targetDir
    $middle=Join-Path $anchor 'Branch'
    $leaf=Join-Path $middle 'Leaf'
    $null=[IO.Directory]::CreateDirectory($leaf)
    [IO.File]::WriteAllText((Join-Path $leaf 'Marker.txt'),'nested')
    Wait-PeerCount 2
    # A release after navigation must never follow the pointer to a different folder.
    Hover-Peer
    Enter-PeerFolder 'Branch'
    $targetDir=$middle
    Wait-PeerCount 1
    Post-Grid 0x202 0 $blank
    Wait-Status 'Drop cancelled'
    if([IO.File]::Exists($dst) -or [IO.File]::Exists((Join-Path $middle 'Alpha.bin'))){throw 'Drop crossed visits'}
    Enter-PeerFolder 'Leaf'
    $targetDir=$leaf
    $dst=Join-Path $leaf 'Alpha.bin'
    Wait-PeerCount 1
    Measure-Peer 'GridNested' $leaf
    Hover-Peer
    Post-Grid 0x202 0 $blank
    Wait-Status '1 copied'
    Wait-PeerCount 2
    Send-GridChord $grid 0x5a
    Wait-Status 'Copy undone'
    Wait-PeerCount 1
    if([IO.File]::Exists($dst)){throw 'Nested undo left output'}
    Await-View Rust $personal 5
    Send-Key $grid 36
    Wait-Selection $grid 0
    Wait-Status '5 items'
    # Leave the watched leaf. Move the original leaf into a different
    # parent of the same name. A leaf-only identity check would accept it.
    Send-Key $list 0x25 $true
    $targetDir=$middle
    Wait-PeerCount 1
    Send-Key $list 0x25 $true
    $targetDir=$anchor
    Wait-PeerCount 2
    $original=Join-Path $Base 'SavedBranch'
    $savedLeaf=Join-Path $original 'Leaf'
    [IO.Directory]::Move($middle,$original)
    $null=[IO.Directory]::CreateDirectory($middle)
    [IO.Directory]::Move($savedLeaf,$leaf)
    Send-GridChord $grid 0x59
    Wait-Status 'Folder changed'
    if([IO.File]::Exists($dst)){throw 'Replaced parent accepted redo'}
    [IO.Directory]::Move($leaf,$savedLeaf)
    [IO.Directory]::Move($middle,(Join-Path $Base 'ReplacementBranch'))
    [IO.Directory]::Move($original,$middle)
    Send-GridChord $grid 0x59
    Wait-Status 'Copy restored'
    Wait-Selection $grid 1
    if(!(Test-PeerBytes) -or [IO.File]::ReadAllText((Join-Path $leaf 'Marker.txt')) -cne 'nested'){throw 'Nested replay mismatch'}
    Send-Key $grid 36
    Wait-Selection $grid 0
    Wait-Status '5 items'
    Wait-PeerCount 2
    Write-Host 'NESTED PASS stale release, live receiver, undo, replaced parent refusal, retry and anchor selection'
}
$app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('--copy-lab "'+$Base+'" --fixture-grid') -PassThru
try{
    $apps=@{Rust=$app}
    $limit=[Diagnostics.Stopwatch]::StartNew()
    do{
        [Threading.Thread]::Sleep(10)
        $app.Refresh()
        if($app.HasExited -or $limit.ElapsedMilliseconds -gt 8000){throw 'Peer source unavailable'}
    }while($app.MainWindowHandle -eq [intptr]::Zero)
    $frames=@{Rust=$app.MainWindowHandle}
    $lists=@{Rust=[Nav]::GetDlgItem($frames.Rust,15)}
    $grid=Await-Control $frames.Rust 14
    Await-View Rust $personal 3
    Send-Key $grid 35
    Wait-Selection $grid 2
    Send-GridChord $grid 13
    Wait-Status 'Choose a personal folder'
    Send-Key $grid 37
    Wait-Selection $grid 1
    Send-GridChord $grid 13
    $limit.Restart()
    do{
        [Threading.Thread]::Sleep(10)
        $peer=[PeerGrid]::Find($targetDir,$app.Id)
        if($limit.ElapsedMilliseconds -gt 8000){throw 'Missing companion frame'}
    }while($peer -eq [intptr]::Zero)
    $list=Await-Control $peer 15
    [PeerGrid]::Arrange($frames.Rust,$peer)
    Wait-PeerCount 1
    $origin=Icon-Point 0 'Alpha.bin'
    $blank=[PeerGrid]::Map($grid,$list,$false)
    $row=[PeerGrid]::Map($grid,$list,$true)
    Post-Grid 0x201 1 $origin
    Post-Grid 0x200 1 $row
    Wait-Status 'Choose a personal folder'
    Post-Grid 0x202 0 $row
    Wait-Status 'Drop cancelled'
    Hover-Peer
    Send-Key $grid 27
    Wait-Status 'Drop cancelled'
    if([IO.File]::Exists($dst)){throw 'Cancelled copy wrote a file'}
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Gate setup failed'}
    Measure-Peer 'GridPeer' $targetDir
    # Hold a desktop drop before the first write. The receiving file list
    # must be able to cancel it without a desktop keystroke.
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr](-1))){throw 'Drop gate setup failed'}
    Hover-Peer
    Post-Grid 0x202 0 $blank
    Wait-Probe 5
    Wait-PeerLabel $peer 'Copying 0/1'
    Send-Key $list 27
    Wait-PeerLabel $peer 'Stopping copy'
    Wait-Status 'Stopping copy'
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Drop gate release failed'}
    Wait-PeerLabel $peer 'Stopped, 0 copied'
    Wait-Status 'Stopped, 0 copied'
    if([IO.File]::Exists($dst)){throw 'Cancelled drop wrote a file'}
    Write-Host 'PEER destination progress and cancellation passed'
    Hover-Peer
    Post-Grid 0x202 0 $blank
    Wait-Status '1 copied'
    Wait-PeerCount 2
    Send-GridChord $grid 0x5a
    Wait-Status 'Copy undone'
    Wait-PeerCount 1
    if([IO.File]::Exists($dst)){throw 'Peer undo left output'}
    Send-GridChord $grid 0x59
    Wait-Status 'Copy restored'
    Wait-PeerCount 2
    if(!(Test-PeerBytes)){throw 'Peer redo bytes'}
    [IO.File]::Move($dst,(Join-Path $Base 'redo.bin'))
    Wait-PeerCount 1
    Await-View Rust $personal 4
    Send-Key $grid 36
    Wait-Selection $grid 0
    Wait-Status '4 items'
    Test-NestedPeer
    & "$PSScriptRoot/grid-return-test.ps1" -Rows $Rows
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr](-1))){throw 'Gate reset failed'}
    Hover-Peer
    Post-Grid 0x202 0 $blank
    $limit.Restart()
    while([Nav]::GetProp($frames.Rust,'Lacksan.Probe.State').ToInt32() -ne 5){
        if($limit.ElapsedMilliseconds -gt 4000){throw 'Missing pre-pin gate'}
        [Threading.Thread]::Sleep(1)
    }
    [IO.Directory]::Move($targetDir,(Join-Path $Base 'Original'))
    $null=[IO.Directory]::CreateDirectory($targetDir)
    if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]5)){throw 'Gate release failed'}
    Wait-Status 'Copy failed'
    if([IO.Directory]::GetFileSystemEntries($targetDir).Length -or [IO.Directory]::GetFileSystemEntries($refused).Length -or
       [Convert]::ToBase64String([IO.File]::ReadAllBytes($src)) -cne $bytes['Alpha.bin']){throw 'Unsafe peer copy'}
    Write-Host 'PEER PASS public refusal, row rejection, Escape, byte parity, live receiver, undo, redo and replacement refusal'
}finally{
    if(!$app.HasExited -and $peer){$null=[Nav]::PostMessage($peer,0x10,[intptr]::Zero,[intptr]::Zero)}
    Close-Host $app
}

& "$PSScriptRoot/grid-bridge-test.ps1" -Base (Join-Path $Lab 'Bridge') -Rows $Rows
