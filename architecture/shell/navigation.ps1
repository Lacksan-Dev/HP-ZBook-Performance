# Disposable test desktop only. Both applications see the same temporary tree.
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
Add-Type -ReferencedAssemblies 'Accessibility.dll' -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Nav {
 [DllImport("user32.dll",EntryPoint="GetWindowLongW")] public static extern int GetWindowLong(IntPtr h,int index);
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
 [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr w,string s);
 [DllImport("user32.dll",EntryPoint="SendMessageW")] public static extern IntPtr List(IntPtr h,int m,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr GetProp(IntPtr h,string key);
 [DllImport("user32.dll",EntryPoint="SendMessageW",CharSet=CharSet.Unicode,ExactSpelling=true)] public static extern IntPtr ReadText(IntPtr h,int m,IntPtr w,StringBuilder s);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern bool SetProp(IntPtr h,string key,IntPtr value);
 [DllImport("oleacc.dll")] static extern int AccessibleObjectFromWindow(IntPtr h,uint id,ref Guid iid,[MarshalAs(UnmanagedType.Interface)] out Accessibility.IAccessible a);
 [StructLayout(LayoutKind.Sequential)] struct Rect { public int left,top,right,bottom; }
 [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Rect r);
 [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int width,int height,uint flags);
 [StructLayout(LayoutKind.Sequential)] struct MonitorInfo {
  public int size;
  public Rect bounds,work;
  public uint flags;
 }
 [DllImport("user32.dll")] static extern IntPtr MonitorFromWindow(IntPtr frame,uint flags);
 [DllImport("user32.dll",EntryPoint="GetMonitorInfoW")] static extern bool GetMonitorInfo(IntPtr monitor,ref MonitorInfo info);
 [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
 [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW")] static extern IntPtr SendTimeout(IntPtr frame,int msg,IntPtr w,IntPtr l,uint flags,uint timeout,out IntPtr result);
 [DllImport("user32.dll")] static extern bool IsIconic(IntPtr frame);
 [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr frame,int cmd);
 public static int Screens(){return GetSystemMetrics(80);}
 static Rect Work(IntPtr frame){
  MonitorInfo info=new MonitorInfo();
  info.size=Marshal.SizeOf(typeof(MonitorInfo));
  if(!GetMonitorInfo(MonitorFromWindow(frame,2),ref info))throw new Exception("Missing monitor");
  return info.work;
 }
 public static bool Inside(IntPtr frame){
  Rect r,area=Work(frame);
  return !IsIconic(frame) && GetWindowRect(frame,out r) && r.left>=area.left && r.top>=area.top &&
    r.right<=area.right && r.bottom<=area.bottom;
 }
 public static void Displace(IntPtr frame){
  // Only this fixture frame moves. Leave every physical display as found.
  int edge=GetSystemMetrics(76)+GetSystemMetrics(78);
  if(!SetWindowPos(frame,IntPtr.Zero,edge+64,32,700,420,0x14) || Inside(frame))
   throw new Exception("Off-screen precondition failed");
 }
 public static double Recover(IntPtr frame,bool display){
  IntPtr result;
  var watch=System.Diagnostics.Stopwatch.StartNew();
  IntPtr sent=SendTimeout(frame,display?0x7e:0x1a,new IntPtr(display?32:47),IntPtr.Zero,2,3000,out result);
  watch.Stop();
  if(sent==IntPtr.Zero)throw new Exception("Monitor notification timeout");
  return watch.Elapsed.TotalMilliseconds;
 }
 public static void MinimizedChange(IntPtr frame){
  ShowWindow(frame,6);
  if(!IsIconic(frame))throw new Exception("Minimize failed");
  Recover(frame,true);
  if(!IsIconic(frame))throw new Exception("Display event activated minimized shell");
  ShowWindow(frame,9);
 }
 static Rect Bounds(IntPtr frame,int id) {
  Rect r;
  IntPtr h=GetDlgItem(frame,id);
  if(!IsWindowVisible(h) || !GetWindowRect(h,out r) || r.right<=r.left || r.bottom<=r.top)
    throw new Exception("Missing layout control "+id);
  return r;
 }
 public static int CheckGrid(IntPtr frame) {
  Rect grid=Bounds(frame,14), address=Bounds(frame,12), first=Bounds(frame,6), last=Bounds(frame,5), tasks=Bounds(frame,24);
  Rect status=Bounds(frame,36);
  if(status.top!=address.top || status.bottom!=address.bottom || status.left<=address.right ||
     first.bottom>=address.top || address.bottom>=grid.top || grid.bottom>=tasks.top ||
     first.left!=grid.left || grid.right!=last.right || grid.right!=tasks.right || grid.right!=status.right)
    throw new Exception("Control overlap or edge mismatch");
  return grid.right-grid.left;
 }
 public static int ResizeGrid(IntPtr frame,int width,int height) {
  if(!SetWindowPos(frame,IntPtr.Zero,0,0,width,height,0x16))throw new Exception("Native resize failed");
  return CheckGrid(frame);
 }
 public static string RowName(IntPtr h,int child){
  Guid iid=typeof(Accessibility.IAccessible).GUID;
  Accessibility.IAccessible a;
  Marshal.ThrowExceptionForHR(AccessibleObjectFromWindow(h,0xfffffffc,ref iid,out a));
  try { return a.get_accName(child); }
  finally { Marshal.ReleaseComObject(a); }
 }
 public static void SelectFile(IntPtr list,IntPtr index){
  if(index.ToInt32()<0)throw new Exception("Missing file row");
  List(list,0x185,IntPtr.Zero,(IntPtr)(-1));
  List(list,0x185,(IntPtr)1,index);
  List(list,0x19e,index,IntPtr.Zero);
  List(list,0x19c,index,IntPtr.Zero);
 }
 public static bool Ready(IntPtr frame,IntPtr list,string title,int count) {
  var s=new StringBuilder(1024);
  GetWindowText(frame,s,s.Capacity);
  if(s.ToString()!=title || !IsWindowVisible(frame))return false;
  if(list==IntPtr.Zero)return true;
  if(IsWindowVisible(list))return List(list,0x18b,IntPtr.Zero,IntPtr.Zero).ToInt32()==count;
  IntPtr grid=GetDlgItem(frame,14);
  if(!IsWindowVisible(grid))grid=GetDlgItem(frame,13);
  return IsWindowVisible(grid) && List(grid,0x1004,IntPtr.Zero,IntPtr.Zero).ToInt32()==count;
 }
}
'@
$apps=@{}
$frames=@{}
$lists=@{}
$monitorRows=[Collections.Generic.List[object]]::new()
$gridRows=[Collections.Generic.List[object]]::new()
$startup=[Collections.Generic.List[object]]::new()
$direct=[Collections.Generic.List[object]]::new()
$updates=[Collections.Generic.List[object]]::new()
$rows=[Collections.Generic.List[object]]::new()
$root=Join-Path $env:TEMP ('FolderLab-'+[guid]::NewGuid())
$child=Join-Path $root 'Child'
$branch=Join-Path $root 'Branch'
function Send-Key($window,[int]$key,[bool]$alt=$false){
    $msg=if($alt){0x104}else{0x100}
    $flags=if($alt){0x20000001}else{1}
    if(![Nav]::PostMessage($window,$msg,[intptr]$key,[intptr]$flags)){throw 'Key delivery failed'}
}
function Await-Control($window,[int]$controlId){
    $timeout=[Diagnostics.Stopwatch]::StartNew()
    do {
        $handle=[Nav]::GetDlgItem($window,$controlId)
        if($handle -ne [intptr]::Zero -and [Nav]::IsWindowVisible($handle)){return $handle}
        if($timeout.ElapsedMilliseconds -gt 8000){throw "Control $controlId unavailable at startup"}
        [Threading.Thread]::Sleep(5)
    }while($true)
}
function Await-View($variant,$path,$count){
    $prefix=if($variant -ne 'ExplorerControl'){'Lacksan | '}else{'Explorer control | '}
    $frame=$frames[$variant]
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while(![Nav]::Ready($frame,$lists[$variant],($prefix+$path),$count)){
        if($apps[$variant].HasExited){throw "$variant exited with code $($apps[$variant].ExitCode)"}
        if($clock.ElapsedMilliseconds -gt 8000){throw "$variant folder timeout (expected $count rows, phase $operation, step $direction)"}
        # Let the native host sample view state independently of its 10ms timer.
        $null=[Nav]::PostMessage($frame,0x8078,[intptr]::Zero,[intptr]::Zero)
        [Threading.Thread]::Sleep(1)
    }
}
function Choose-Folder($name){
    $idx=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name)
    if($idx.ToInt32() -lt 0){throw 'Missing folder row'}
    [Nav]::SelectFile($lists.Rust,$idx)
    Send-Key $lists.Rust 13
}
function Assert-Selection($name){
    Assert-Marked @($name)
}
function Assert-Marked([string[]]$names){
    if([Nav]::List($lists.Rust,0x190,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne $names.Length){throw 'Wrong selection count'}
    foreach($name in $names){
        $index=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),$name)
        if($index.ToInt32() -lt 0 -or [Nav]::List($lists.Rust,0x187,$index,[intptr]::Zero).ToInt32() -ne 1){throw 'Selection identity lost'}
    }
}
function Wait-Status($expected){
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $label=[Nav]::GetDlgItem($frames.Rust,36)
    $text=[Text.StringBuilder]::new(64)
    do {
        $null=[Nav]::ReadText($label,13,[intptr]64,$text)
        if($text.ToString() -ceq $expected){return}
        if($clock.ElapsedMilliseconds -gt 3000){throw "Expected status $expected, got $text"}
        [Threading.Thread]::Sleep(1)
    }while($true)
}
function Test-Multiple {
    # Use only directories for the Enter guard, even if activation regresses.
    $list=$lists.Rust
    [Nav]::SelectFile($list,[Nav]::SendMessage($list,0x1a2,[intptr](-1),'Branch'))
    $null=[Nav]::List($list,0x185,[intptr]1,[Nav]::SendMessage($list,0x1a2,[intptr](-1),'Child'))
    Assert-Marked @('Branch','Child')
    Send-Key $list 13
    Wait-Status '2 selected'
    Send-Key $list 27
    Wait-Status '128 items'
    Assert-Marked @()
    foreach($trial in 0..20){
        $status='failed'
        $clock=[Diagnostics.Stopwatch]::StartNew()
        try{
            # LB_SELITEMRANGE, wake the UI loop, then observe the native status label.
            $null=[Nav]::List($list,0x19b,[intptr]1,[intptr](31 -shl 16))
            $null=[Nav]::PostMessage($frames.Rust,0,[intptr]::Zero,[intptr]::Zero)
            Wait-Status '32 selected'
            $clock.Stop()
            if([Nav]::List($list,0x190,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 32){throw 'Range count'}
            Send-Key $list 27
            Wait-Status '128 items'
            Assert-Marked @()
            $status='ok'
        }finally{
            $rows.Add([pscustomobject]@{operation='RangeStatus';variant='Rust';trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status=$status})
        }
    }
    $a=@($rows|Where-Object {$_.operation -eq 'RangeStatus' -and $_.trial -gt 0}|ForEach-Object {$_.ms}|Sort-Object)
    Write-Host "MULTI range to status 32/128 n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
}
function Measure-Updates {
    $probe=Join-Path $child 'AAA.txt'
    $compare=$true
    $sequence=0
    foreach($round in 0..10){
        foreach($change in 'Create','Delete'){
            $sequence++
            $create=$change -eq 'Create'
            $expected=if($create){65}else{64}
            $rustMs=$refMs=$null
            $timer=[Diagnostics.Stopwatch]::StartNew()
            if($create){[IO.File]::WriteAllText($probe,'')}else{[IO.File]::Delete($probe)}
            do{
                if($compare -and $null -eq $refMs){
                    # A unique request ID excludes delayed replies from the previous change.
                    $null=[Nav]::PostMessage($frames.ExplorerControl,0x8079,[intptr]$expected,[intptr]$sequence)
                    if([Nav]::GetProp($frames.ExplorerControl,'Lacksan.Test.Observed').ToInt32() -eq $sequence){
                        $refMs=$timer.Elapsed.TotalMilliseconds
                    }
                }
                if($null -eq $rustMs -and [Nav]::List($lists.Rust,0x18b,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq $expected){
                    $rustMs=$timer.Elapsed.TotalMilliseconds
                }
                if($null -ne $rustMs -and (!$compare -or $null -ne $refMs)){break}
                [Threading.Thread]::Sleep(4)
            }while($timer.ElapsedMilliseconds -lt 6000)
            $found=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'AAA.txt').ToInt32() -ge 0
            $status=if($null -eq $rustMs){'timeout'}elseif($found -ne $create){'wrong-name'}else{'ok'}
            $updates.Add([pscustomobject]@{operation=$change;variant='Rust';trial=$round;ms=$rustMs;status=$status})
            if($compare){
                $refStatus=if($null -eq $refMs){'timeout'}else{'ok'}
                $updates.Add([pscustomobject]@{operation=$change;variant='ExplorerControl';trial=$round;ms=$refMs;status=$refStatus})
                if($null -eq $refMs){
                    Write-Warning "FOLDERWATCH ExplorerControl $change timeout trial=$round. Continuing Rust checks."
                    $compare=$false
                }
            }
            if($status -ne 'ok'){throw "Rust $change $status trial=$round"}
            Assert-Selection 'child1.txt'
        }
    }
    foreach($change in 'Create','Delete'){
        foreach($side in 'Rust','ExplorerControl'){
            $a=@($updates|Where-Object {$_.operation -eq $change -and $_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
            if($a.Count -eq 10){
                Write-Host "FOLDERWATCH $change $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
            }
        }
    }
}
function Test-Changes {
    # Same-count rename must clear selection instead of choosing a neighbor.
    $old=Join-Path $child 'child1.txt'
    $new=Join-Path $child 'renamed.txt'
    [IO.File]::Move($old,$new)
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'renamed.txt').ToInt32() -lt 0){
        if($timer.ElapsedMilliseconds -gt 6000){throw 'Rename timeout'}
        [Threading.Thread]::Sleep(5)
    }
    if([Nav]::List($lists.Rust,0x190,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0){throw 'Selected neighbor on rename'}
    [IO.File]::Move($new,$old)
    foreach($i in 1..32){[IO.File]::WriteAllText((Join-Path $child "burst$i.txt"),'')}
    Await-View Rust $child 96
    foreach($i in 1..32){[IO.File]::Delete((Join-Path $child "burst$i.txt"))}
    Await-View Rust $child 64
    if([Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'child1.txt').ToInt32() -lt 0){throw 'Missing restored path'}
    Write-Host 'FOLDERWATCH PASS selection, rename and 32-file burst'
}
function Set-AddressText([string]$text){
    if([Nav]::SendMessage($address,12,[intptr]::Zero,$text) -eq [intptr]::Zero){throw 'Address delivery failed'}
}
function Assert-Address([string]$text){
    $buffer=[Text.StringBuilder]::new(32768)
    $null=[Nav]::ReadText($address,13,[intptr]$buffer.Capacity,$buffer)
    if($buffer.ToString() -cne $text){throw 'Address mismatch'}
}
function Test-VirtualList {
    function Switch-Contrast([int]$expected){
        Send-Key ([Nav]::GetDlgItem($frames.Rust,25)) 13
        $check=Await-Control $frames.Rust 35
        if([Nav]::RowName($check,0) -cne 'High contrast'){throw 'Contrast accessible name'}
        $available=[Nav]::IsWindowEnabled($check)
        $clock=[Diagnostics.Stopwatch]::StartNew()
        if($available){
            $null=[Nav]::List($check,0xf5,[intptr]::Zero,[intptr]::Zero)
            while([Nav]::List($check,0xf0,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne $expected){
                if($clock.ElapsedMilliseconds -gt 3000){throw 'Contrast activation timeout'}
                [Threading.Thread]::Sleep(2)
            }
        }
        Send-Key ([Nav]::GetDlgItem($frames.Rust,27)) 27
        while([Nav]::IsWindowVisible($check)){
            if($clock.ElapsedMilliseconds -gt 5000){throw 'Contrast close timeout'}
            [Threading.Thread]::Sleep(2)
        }
        return $available
    }
    $contrast=Switch-Contrast 1
    # Only folders are present at the activation target.
    $last=Join-Path $large 'zzz'
    $null=[IO.Directory]::CreateDirectory($last)
    Set-AddressText $large
    Send-Key $address 13
    Await-View Rust $large 2049
    $grid=Await-Control $frames.Rust 13
    if([Nav]::GetWindowLong($grid,-16) -band 4){throw "Virtual list single-select"}
    if($contrast -and ([Nav]::List($grid,0x1023,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0xffffff -or
       [Nav]::List($grid,0x1000,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0)){throw 'Virtual list palette'}
    if([Nav]::RowName([Nav]::GetDlgItem($frames.Rust,36),0) -cne '2049 items'){throw 'Virtual folder count'}
    Send-Key $grid 0x23
    Wait-Selection $grid 2048
    if([Nav]::List($grid,0x1027,[intptr]::Zero,[intptr]::Zero).ToInt32() -le 0){throw 'End failed to scroll'}
    $insert=Join-Path $large 'aaa.txt'
    [IO.File]::WriteAllText($insert,'')
    Await-View Rust $large 2050
    Wait-Selection $grid 2049
    if([Nav]::RowName($grid,2050) -cne 'zzz'){throw 'Selection identity lost'}
    Send-Key $grid 13
    Await-View Rust $last 0
    Send-Key $lists.Rust 37 $true
    Await-View Rust $large 2050
    Wait-Selection $grid 2049
    Send-Key $grid 0x24
    Wait-Selection $grid 0
    Send-Key $grid 37 $true
    Await-View Rust $child 64
    if([Nav]::IsWindowVisible($grid)){throw 'Virtual list remained visible'}
    if($contrast){$null=Switch-Contrast 0}
    Write-Host "CONTRAST accessible checkbox, virtual list custom palette tested=$contrast"
    Write-Host 'VIRTUAL PASS accessible names, End, live insertion, activation, Back, Home and small view'
}
function Wait-Selection($grid,[int]$expected){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::List($grid,0x100c,[intptr](-1),[intptr]2).ToInt32() -ne $expected){
        if($timer.ElapsedMilliseconds -gt 3000){throw "Selection timeout at $expected"}
        [Threading.Thread]::Sleep(2)
    }
}
function Measure-Address([int]$size=0) {
    $largeRun=$size -gt 0
    $sides=if($largeRun){'Rust','Eager','ExplorerControl'}else{'Rust','ExplorerControl'}
    $directions=if($size -eq 16384){'Huge','ReturnHuge'}elseif($largeRun){'Large','Return'}else{'Parent','Child'}
    foreach($round in 0..10){
        $order=if($largeRun){
            # Reverse each of five pairs, rotating the first position.
            $r=[math]::Floor(($round+1)/2)
            $indices=if($round%2){0,1,2}else{2,1,0}
            foreach($k in $indices){$sides[([int]$r+$k)%3]}
        }elseif($round%2){'Rust','ExplorerControl'}else{'ExplorerControl','Rust'}
        foreach($direction in $directions){
            switch($direction){
                'Parent' {$target=$root; $expected=128; $selector=0}
                'Large' {$target=$large; $expected=2048; $selector=2}
                'Huge' {$target=$huge; $expected=16384; $selector=3}
                default {$target=$child; $expected=64; $selector=1}
            }
            foreach($side in $order){
                $timer=$null
                $status='failed'
                try{
                    if($side -ne 'ExplorerControl'){
                        $field=[Nav]::GetDlgItem($frames[$side],12)
                        if([Nav]::SendMessage($field,12,[intptr]::Zero,$target) -eq [intptr]::Zero){throw 'Address input failed'}
                    }
                    $timer=[Diagnostics.Stopwatch]::StartNew()
                    if($side -ne 'ExplorerControl'){
                        Send-Key $field 13
                    }elseif(![Nav]::PostMessage($frames.ExplorerControl,0x807a,[intptr]$selector,[intptr]::Zero)){
                        throw 'Direct browse delivery failed'
                    }
                    Await-View $side $target $expected
                    $timer.Stop()
                    if($side -eq 'Rust'){Assert-Address $target}
                    if($selector -ge 2 -and $side -ne 'ExplorerControl'){
                        $grid=[Nav]::GetDlgItem($frames[$side],13)
                        $format=if($selector -eq 2){'row{0:D4}.txt'}else{'row{0:D5}.txt'}
                        foreach($index in 1,($expected/2),$expected){
                            $sample=$format -f [int]$index
                            if($side -eq 'Rust'){
                                if(![Nav]::IsWindowVisible($grid)){throw 'Virtual view missing'}
                                $actual=[Nav]::RowName($grid,$index)
                                if($actual -cne $sample){throw "Virtual label mismatch at row $index"}
                            }elseif([Nav]::SendMessage($lists.Eager,0x1a2,[intptr](-1),$sample).ToInt32() -ne ($index-1)){
                                throw 'Eager directory row mismatch'
                            }
                        }
                    }
                    $status='ok'
                }finally{
                    $elapsed=if($timer){$timer.Elapsed.TotalMilliseconds}else{$null}
                    $direct.Add([pscustomobject]@{operation=$direction;variant=$side;trial=$round;ms=$elapsed;status=$status})
                }
            }
        }
    }
    foreach($direction in $directions){
        foreach($side in $sides){
            $a=@($direct|Where-Object {$_.trial -gt 0 -and $_.operation -eq $direction -and $_.variant -eq $side -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
            if($a.Count -ne 10){throw 'Incomplete direct pairs'}
            Write-Host "ADDRESS $direction $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
        }
    }
}
function Test-Address {
    # Give Back and Forward a known pair independent of benchmark order.
    Set-AddressText $root
    Send-Key $address 13
    Await-View Rust $root 128
    Set-AddressText $child
    Send-Key $address 13
    Await-View Rust $child 64
    # Entering an unavailable path or a file keeps Forward and the draft intact.
    Send-Key $lists.Rust 37 $true
    Await-View Rust $root 128
    foreach($bad in 'MissingFolder','parent1.txt','C:relative'){
        Set-AddressText $bad
        Send-Key $address 13
        Await-View Rust ($root+' (destination unavailable)') 128
        Assert-Address $bad
        Send-Key $address 27
        Await-View Rust $root 128
        Assert-Address $root
    }
    Send-Key $lists.Rust 39 $true
    Await-View Rust $child 64
    Assert-Address $child
    $name=([string][char]0x6771)+[char]0x4eac+' Files'
    $nested=Join-Path $child $name
    $draft='"'+$name+'"'
    Set-AddressText $draft
    $null=[IO.Directory]::CreateDirectory($nested)
    Await-View Rust $child 65
    Assert-Address $draft
    Send-Key $address 13
    Await-View Rust $nested 0
    Assert-Address $nested
    Set-AddressText '..'
    Send-Key $address 13
    Await-View Rust $child 65
    Assert-Address $child
    [IO.Directory]::Delete($nested)
    Await-View Rust $child 64
    # Deselect the field first, then verify Alt+D selects the entire address.
    $null=[Nav]::List($address,0xb1,[intptr]::Zero,[intptr]::Zero)
    Send-Key $lists.Rust 0x44 $true
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::List($address,0xb0,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne ($child.Length -shl 16)){
        if($clock.ElapsedMilliseconds -gt 3000){throw 'Alt+D selection failed'}
        [Threading.Thread]::Sleep(2)
    }
    Send-Key $address 27
    Write-Host 'ADDRESS PASS Unicode, relative, folder-only, rollback, drafts, Escape and Alt+D'
}
function Wait-Probe([int]$state){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    while([Nav]::GetProp($frames.Rust,'Lacksan.Probe.State').ToInt32() -ne $state){
        if($apps.Rust.HasExited -or $timer.ElapsedMilliseconds -gt 5000){throw "Reader gate timeout $state"}
        [Threading.Thread]::Sleep(2)
    }
}
function Test-Cancellation {
    # Use a separate binary with a worker gate. Exclude this test from timings.
    $fixture=Join-Path $root 'Cancel'
    foreach($folder in 'SlowEscape','SlowReplace','Fast'){
        $null=[IO.Directory]::CreateDirectory((Join-Path $fixture $folder))
    }
    $probe=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('"'+$fixture+'"') -PassThru
    try{
        $apps=@{Rust=$probe}
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do {
            Start-Sleep -Milliseconds 15
            $probe.Refresh()
            if($probe.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Reader probe startup failed'}
        }while($probe.MainWindowHandle -eq [intptr]::Zero)
        $frames=@{Rust=$probe.MainWindowHandle}
        $lists=@{Rust=(Await-Control $frames.Rust 15)}
        Await-View Rust $fixture 3
        $address=Await-Control $frames.Rust 12
        Assert-Address $fixture
        foreach($id in 1,2){
            Write-Host "ASYNC testing held reader $id"
            $name=if($id -eq 1){'SlowEscape'}else{'SlowReplace'}
            Set-AddressText $name
            Send-Key $address 13
            Wait-Probe $id
            Await-View Rust ($fixture+' (loading)') 3
            if($id -eq 1){
                Send-Key $address 27
                Await-View Rust $fixture 3
                Assert-Address $fixture
            }else{
                Set-AddressText 'Fast'
                Send-Key $address 13
                Await-View Rust (Join-Path $fixture 'Fast') 0
            }
            if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]$id)){throw 'Gate release failed'}
            Wait-Probe ($id+10)
        }
        Send-Key $lists.Rust 37 $true
        Await-View Rust $fixture 3
        if([Nav]::IsWindowEnabled([Nav]::GetDlgItem($frames.Rust,6))){throw 'Cancelled visit leaked into history'}
        Write-Host 'ASYNC PASS Escape and replacement completed while readers were held, history intact'
    }finally{Close-Host $probe}
}
function Test-FirstRead {
    $fixture=Join-Path $root 'SlowStartup'
    $fast=Join-Path $fixture 'Fast'
    $null=[IO.Directory]::CreateDirectory($fast)
    $probe=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('"'+$fixture+'"') -PassThru
    try{
        $apps=@{Rust=$probe}
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do {
            [Threading.Thread]::Sleep(5)
            $probe.Refresh()
            if($probe.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Initial read probe startup failed'}
        }while($probe.MainWindowHandle -eq [intptr]::Zero)
        $frames=@{Rust=$probe.MainWindowHandle}
        $lists=@{Rust=(Await-Control $frames.Rust 15)}
        $address=Await-Control $frames.Rust 12
        Wait-Probe 3
        Await-View Rust ($fixture+' (loading)') 0
        Set-AddressText 'unfinished draft'
        Assert-Address 'unfinished draft'
        if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]3)){throw 'Startup release failed'}
        Wait-Probe 13
        Await-View Rust $fixture 1
        Assert-Address 'unfinished draft'
        [Nav]::SelectFile($lists.Rust,[intptr]::Zero)
        Assert-Selection 'Fast'
        foreach($attempt in 1,2){
            Send-Key ([Nav]::GetDlgItem($frames.Rust,2)) 13
            $edit=Await-Control $frames.Rust 10
            if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]4)){throw 'Gate reset failed'}
            Send-Key $edit 27
            Wait-Probe 3
            Await-View Rust ($fixture+' (loading)') 0
            if($attempt -eq 2){
                Set-AddressText 'Fast'
                Send-Key $address 13
                # This must complete before the previous monitor is released.
                Await-View Rust $fast 0
            }
            if(![Nav]::SetProp($frames.Rust,'Lacksan.Probe.Release',[intptr]3)){throw 'Return release failed'}
            Wait-Probe 13
            if($attempt -eq 1){
                Await-View Rust $fixture 1
                Assert-Selection 'Fast'
            }
        }
        [IO.File]::WriteAllText((Join-Path $fast 'fresh.txt'),'')
        Await-View Rust $fast 1
        Assert-Address $fast
        if([Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'fresh.txt').ToInt32() -ne 0){throw 'Stale startup snapshot'}
        Write-Host 'STARTUP PASS held read, draft, Programs return, selection, replacement, empty folder and live recovery'
    }finally{Close-Host $probe}
}
function Measure-Startup($folder) {
    $names='Async','Sync','ExplorerControl'
    $bins='startup.exe','sync.exe','explorer-view.exe'
    foreach($round in 0..10){
        $offset=[int][math]::Floor(($round+1)/2)
        $order=if($round%2){0,1,2}else{2,1,0}
        foreach($pos in $order){
            $n=($pos+$offset)%3
            $side=$names[$n]
            $exe=Join-Path $PSScriptRoot $bins[$n]
            $arg='"'+$folder+'" --startup-large'
            $app=$ack=$ready=$null
            $status='failed'
            $timer=[Diagnostics.Stopwatch]::StartNew()
            try{
                $app=Start-Process $exe -ArgumentList $arg -PassThru
                do {
                    $app.Refresh()
                    if($app.HasExited){throw "$side startup process exited"}
                    $frame=$app.MainWindowHandle
                    if($timer.ElapsedMilliseconds -gt 12000){$status='timeout';throw "$side startup frame timeout"}
                    if($frame -eq [intptr]::Zero){[Threading.Thread]::Sleep(1)}
                }while($frame -eq [intptr]::Zero)
                if(![Nav]::PostMessage($frame,0x807b,[intptr]::Zero,[intptr]::Zero)){throw 'Startup message failed'}
                $prefix=if($side -eq 'ExplorerControl'){'Explorer control | '}else{'Lacksan | '}
                do {
                    if($app.HasExited){throw "$side exited before readiness"}
                    if($null -eq $ack){
                        # A nested initialization loop can dispatch a posted message before
                        # the main loop sees it. Repeat the same idempotent ping until seen.
                        if([Nav]::GetProp($frame,'Lacksan.Probe.Pumped') -ne [intptr]::Zero){
                            $ack=$timer.Elapsed.TotalMilliseconds
                        }elseif(![Nav]::PostMessage($frame,0x807b,[intptr]::Zero,[intptr]::Zero)){
                            throw 'Startup ping failed'
                        }
                    }
                    # Query the count only after the ready caption is published.
                    if($null -eq $ready -and [Nav]::Ready($frame,[intptr]::Zero,($prefix+$folder),0)){
                        $grid=[Nav]::GetDlgItem($frame,13)
                        if($side -eq 'ExplorerControl' -or ([Nav]::IsWindowVisible($grid) -and [Nav]::List($grid,0x1004,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq 16384)){
                            $ready=$timer.Elapsed.TotalMilliseconds
                        }
                    }
                    if($timer.ElapsedMilliseconds -gt 12000){$status='timeout';throw "$side startup readiness timeout trial=$round pump_ms=$ack listing_ms=$ready"}
                    if($null -ne $ready -and $null -ne $ack){break}
                    [Threading.Thread]::Sleep(1)
                }while($true)
                if($side -ne 'ExplorerControl'){
                    foreach($i in 1,8192,16384){
                        if([Nav]::RowName($grid,$i) -cne ('row{0:D5}.txt' -f $i)){throw 'Startup row mismatch'}
                    }
                }
                $status='ok'
            }finally{
                $startup.Add([pscustomobject]@{variant=$side;trial=$round;position=$order.IndexOf($pos);pump_ms=$ack;listing_ms=$ready;status=$status})
                if($app){Close-Host $app}
            }
        }
    }
    foreach($side in $names){
        $samples=@($startup|Where-Object {$_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'})
        if($samples.Count -ne 10){throw 'Incomplete startup trials'}
        foreach($metric in 'pump_ms','listing_ms'){
            $a=@($samples|ForEach-Object {$_.$metric}|Sort-Object)
            Write-Host "STARTUP $side $metric n=10 median=$(($a[4]+$a[5])/2) p95=$($a[9])"
        }
    }
}
function Test-MergedDesktop($personal,$public,$target) {
    $live=Join-Path $root 'Public Live'
    $arg='"'+$personal+'" --desktop "'+$live+'"'
    $apps=@{}
    $frames=@{}
    $lists=@{}
    $app=Start-Process "$PSScriptRoot\desktop.exe" -ArgumentList $arg -PassThru
    try{
        $apps.Rust=$app
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do {
            $app.Refresh()
            if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Merged grid frame unavailable'}
            $frames.Rust=$app.MainWindowHandle
            [Threading.Thread]::Sleep(2)
        }while($frames.Rust -eq [intptr]::Zero)
        $grid=Await-Control $frames.Rust 14
        if([Nav]::GetWindowLong($grid,-16) -band 4){throw "Desktop grid single-select"}
        $lists.Rust=[Nav]::GetDlgItem($frames.Rust,15)
        Await-View Rust ($personal+' (Public Desktop unavailable)') 64
        Send-Key $grid 35
        Wait-Selection $grid 63
        [IO.Directory]::Move($public,$live)
        Await-View Rust $personal 128
        Wait-Selection $grid 125
        if([Nav]::RowName($grid,126) -cne 'row0125.txt'){throw 'Recovery lost personal selection'}
        Send-Key $grid 35
        Wait-Selection $grid 127
        Send-Key $grid 13
        Await-View Rust (Join-Path $live 'zzzFolder') 0
        Send-Key $lists.Rust 37 $true
        Await-View Rust $personal 128
        Wait-Selection $grid 127

        # Two harmless shortcuts with different arguments prove which path wins.
        $shell=New-Object -ComObject WScript.Shell
        $localLink=Join-Path $personal 'zzzzTEST.lnk'
        $publicLink=Join-Path $live 'zzzzTest.lnk'
        foreach($source in 'personal','public'){
            $path=if($source -eq 'personal'){$localLink}else{$publicLink}
            $link=$shell.CreateShortcut($path)
            $link.TargetPath=$target
            $link.Arguments=$source
            $link.Save()
        }
        # Observe a public change after both writes before checking deduplication.
        $probe=Join-Path $live 'AAProbe.txt'
        [IO.File]::WriteAllText($probe,'')
        Await-View Rust $personal 130
        [IO.File]::Delete($probe)
        Await-View Rust $personal 129
        foreach($source in 'personal','public'){
            $name=if($source -eq 'personal'){'zzzzTEST.lnk'}else{'zzzzTest.lnk'}
            $timer.Restart()
            while([Nav]::RowName($grid,129) -cne $name){
                if($timer.ElapsedMilliseconds -gt 5000){throw "Wrong $source shortcut label"}
                [Threading.Thread]::Sleep(10)
            }
            if($source -eq 'public'){Wait-Selection $grid -1}
            Send-Key $grid 35
            Wait-Selection $grid 128
            Send-Key $grid 13
            $timer.Restart()
            while(!(Test-Path -LiteralPath (Join-Path $root "$source.ok"))){
                if($timer.ElapsedMilliseconds -gt 5000){throw "Wrong $source shortcut target"}
                [Threading.Thread]::Sleep(10)
            }
            if($source -eq 'personal'){
                if(Test-Path -LiteralPath (Join-Path $root 'public.ok')){throw 'Unexpected public activation'}
                [IO.File]::Delete($localLink)
            }
        }
        [IO.File]::Delete($publicLink)
        Await-View Rust $personal 128
        Wait-Selection $grid -1
        Write-Host 'MERGED PASS missing root recovery, interleaved selection, public folder and Back, personal precedence, public activation, stale selection cleared'
    }finally{Close-Host $app}
}
function Test-MonitorRecovery($frame,$grid){
    $screens=[Nav]::Screens()
    if($screens -lt 1){throw 'Missing monitor for recovery probe'}
    $timer=[Diagnostics.Stopwatch]::new()
    foreach($round in 0..10){
        $order=if($round%2){'Display','WorkArea'}else{'WorkArea','Display'}
        foreach($signal in $order){
            $status='failed'
            $ms=$null
            try{
                [Nav]::Displace($frame)
                $ms=[Nav]::Recover($frame,($signal -eq 'Display'))
                if(![Nav]::Inside($frame)){throw "$signal left frame outside work area"}
                Wait-Selection $grid 127
                if([Nav]::RowName($grid,128) -cne 'zzzFolder'){throw 'Recovery lost selected item'}
                $status='ok'
            }finally{
                $monitorRows.Add([pscustomobject]@{signal=$signal;trial=$round;monitors=$screens;ms=$ms;status=$status})
            }
        }
    }
    foreach($signal in 'Display','WorkArea'){
        $a=@($monitorRows|Where-Object {$_.trial -gt 0 -and $_.signal -eq $signal -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete monitor samples'}
        Write-Host "RECOVERY simulated=$signal n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
    [Nav]::Displace($frame)
    Send-Key $grid 0x77
    $timer.Restart()
    while(![Nav]::Inside($frame)){
        if($timer.ElapsedMilliseconds -gt 5000){throw 'F8 failed to reach a work area'}
        [Threading.Thread]::Sleep(5)
    }
    [Nav]::Displace($frame)
    [Nav]::MinimizedChange($frame)
    $timer.Restart()
    while(![Nav]::Inside($frame)){
        if($timer.ElapsedMilliseconds -gt 5000){throw 'Deferred monitor recovery failed'}
        [Threading.Thread]::Sleep(5)
    }
    Wait-Selection $grid 127
    $null=[Nav]::CheckGrid($frame)
    Write-Host "MONITOR PASS displays=$screens off-screen recovery, F8, minimize and restore, grid selection"
}
function Test-Display($folder) {
    # Keep injected DPI values out of desktop.exe and measured trials.
    $app=Start-Process "$PSScriptRoot\probe.exe" -ArgumentList ('"'+$folder+'" --desktop') -PassThru
    try {
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do {
            [Threading.Thread]::Sleep(5)
            $app.Refresh()
            if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Layout probe unavailable'}
        }while($app.MainWindowHandle -eq [intptr]::Zero)
        $frame=$app.MainWindowHandle
        $apps=@{Rust=$app}
        $frames=@{Rust=$frame}
        $grid=Await-Control $frame 14
        $lists=@{Rust=[Nav]::GetDlgItem($frame,15)}
        Await-View Rust $folder 128
        Send-Key $grid 35
        Wait-Selection $grid 127
        if([Nav]::RowName([Nav]::GetDlgItem($frame,36),0) -cne '128 items'){throw 'Grid status accessibility'}
        $small=[Nav]::ResizeGrid($frame,710,440)
        $large=[Nav]::ResizeGrid($frame,1010,680)
        if($large -le $small){throw 'Grid width failed to grow with the frame'}
        Wait-Selection $grid 127
        foreach($dpi in 96,120,144,192,96){
            $expected=[int]($dpi/3)
            if(![Nav]::PostMessage($frame,0x807c,[intptr]$dpi,[intptr]::Zero)){throw 'Scale probe delivery failed'}
            $timer.Restart()
            while([Nav]::GetProp($frame,'Lacksan.Probe.IconSize').ToInt32() -ne $expected){
                if($app.HasExited -or $timer.ElapsedMilliseconds -gt 5000){throw "DPI $dpi image size mismatch"}
                [Threading.Thread]::Sleep(2)
            }
            $spacing=[Nav]::List($grid,0x1033,[intptr]::Zero,[intptr]::Zero).ToInt32()
            $x=$spacing -band 65535
            $y=$spacing -shr 16
            if($x -lt 112*$dpi/96 -or $y -ne 84*$dpi/96){throw "DPI $dpi spacing $x x $y"}
            [Nav]::CheckGrid($frame)
            Wait-Selection $grid 127
            if([Nav]::RowName($grid,128) -cne 'zzzFolder'){throw 'DPI changed accessible identity'}
            Write-Host "LAYOUT simulated_dpi=$dpi icon_px=$expected cell_px=$x,$y"
        }
        Test-MonitorRecovery $frame $grid
        Send-Key $grid 13
        Await-View Rust (Join-Path $folder 'zzzFolder') 0
        Send-Key $lists.Rust 37 $true
        Await-View Rust $folder 128
        Wait-Selection $grid 127
        Write-Host "LAYOUT PASS native resize widths=$small,$large synthetic scale round trip, selection, activation and Back"
    }finally{Close-Host $app}
}
function Test-DesktopGrid {
    $fixture=Join-Path $root 'Grid'
    $first=Join-Path $fixture '000Folder'
    $last=Join-Path $fixture 'zzzFolder'
    $null=New-Item -Type Directory -Path $first,$last -Force
    foreach($i in 1..126){[IO.File]::WriteAllText((Join-Path $fixture ('row{0:D4}.txt' -f $i)),'')}
    $arg='"'+$fixture+'" --desktop'
    # Same visible names as the flat reference. Split odd/even across roots.
    $personal=Join-Path $root 'Personal Grid'
    $public=Join-Path $root 'Public Grid'
    $null=New-Item -Type Directory -Path (Join-Path $personal '000Folder'),(Join-Path $public 'zzzFolder') -Force
    foreach($i in 1..126){
        $source=if($i%2){$personal}else{$public}
        [IO.File]::WriteAllText((Join-Path $source ('row{0:D4}.txt' -f $i)),'')
    }
    $mergedArg='"'+$personal+'" --desktop "'+$public+'"'
    $apps=@{}
    $frames=@{}
    $lists=@{}
    foreach($round in 0..10){
        $variants='Rust','RustMerged','ExplorerControl'
        $offset=[int][math]::Floor(($round+1)/2)
        $order=if($round%2){0,1,2}else{2,1,0}
        foreach($pos in $order){
            $side=$variants[($pos+$offset)%3]
            $exe=if($side -eq 'ExplorerControl'){'explorer-view.exe'}else{'desktop.exe'}
            $prefix=if($side -eq 'ExplorerControl'){'Explorer control | '}else{'Lacksan | '}
            $folder=if($side -eq 'RustMerged'){$personal}else{$fixture}
            $launch=if($side -eq 'RustMerged'){$mergedArg}else{$arg}
            $app=$ready=$null
            $status='failed'
            $timer=[Diagnostics.Stopwatch]::StartNew()
            try {
                $app=Start-Process "$PSScriptRoot\$exe" -ArgumentList $launch -PassThru
                do {
                    $app.Refresh()
                    if($app.HasExited){throw "$side grid exited code=$($app.ExitCode)"}
                    $frame=$app.MainWindowHandle
                    if($frame -ne [intptr]::Zero){
                        if([Nav]::Ready($frame,[intptr]::Zero,($prefix+$folder),0)){
                            $grid=[Nav]::GetDlgItem($frame,14)
                            if($side -eq 'ExplorerControl' -or ([Nav]::IsWindowVisible($grid) -and [Nav]::List($grid,0x1004,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq 128)){
                                $ready=$timer.Elapsed.TotalMilliseconds
                                break
                            }
                        }
                        $null=[Nav]::PostMessage($frame,0x8078,[intptr]::Zero,[intptr]::Zero)
                    }
                    if($timer.ElapsedMilliseconds -gt 12000){$status='timeout';throw "$side icon view readiness timeout"}
                    [Threading.Thread]::Sleep(1)
                }while($true)
                if($side -ne 'ExplorerControl'){
                    if(([Nav]::GetWindowLong($grid,-16) -band 3) -ne 0 -or [Nav]::List($grid,0x1002,[intptr]::Zero,[intptr]::Zero) -eq [intptr]::Zero){throw 'Missing native large icons'}
                    if($round -eq 0){
                        foreach($i in 1..126){
                            if([Nav]::RowName($grid,($i+1)) -cne ('row{0:D4}.txt' -f $i)){throw "$side merged name mismatch at $i"}
                        }
                    }
                    if([Nav]::RowName($grid,1) -cne '000Folder' -or [Nav]::RowName($grid,128) -cne 'zzzFolder'){throw 'Accessible icon names differ'}
                }
                $status='ok'
            }finally{
                $gridRows.Add([pscustomobject]@{variant=$side;trial=$round;position=$order.IndexOf($pos);items=128;ms=$ready;elapsed_ms=$timer.Elapsed.TotalMilliseconds;status=$status})
                if($app){Close-Host $app}
            }
        }
    }
    foreach($side in $variants){
        $a=@($gridRows|Where-Object {$_.variant -eq $side -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Incomplete grid pairs'}
        Write-Host "GRID $side n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }

    Test-Display $fixture
    # Launch only a generated marker program through a fixture shortcut.
    $target=Join-Path $root 'GridTarget.exe'
    Add-Type -OutputAssembly $target -OutputType WindowsApplication -TypeDefinition @'
public class GridTarget {
 public static void Main(string[] args) {
  string marker = args.Length == 0 ? "grid.ok" : args[0] == "personal" ? "personal.ok" : "public.ok";
  System.IO.File.WriteAllText(System.IO.Path.Combine(System.AppDomain.CurrentDomain.BaseDirectory,marker),"ok");
 }
}
'@
    $link=(New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $fixture 'zzzzTest.lnk'))
    $link.TargetPath=$target
    $link.Save()
    $app=Start-Process "$PSScriptRoot\desktop.exe" -ArgumentList $arg -PassThru
    try{
        $apps.Rust=$app
        $timer=[Diagnostics.Stopwatch]::StartNew()
        do{
            $app.Refresh()
            if($app.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Grid frame unavailable'}
            $frames.Rust=$app.MainWindowHandle
            [Threading.Thread]::Sleep(2)
        }while($frames.Rust -eq [intptr]::Zero)
        $grid=Await-Control $frames.Rust 14
        if([Nav]::GetWindowLong($grid,-16) -band 4){throw "Desktop grid single-select"}
        $lists.Rust=[Nav]::GetDlgItem($frames.Rust,15)
        Await-View Rust $fixture 129
        Send-Key $grid 36
        Wait-Selection $grid 0
        Send-Key $grid 13
        Await-View Rust $first 0
        Send-Key $lists.Rust 37 $true
        Await-View Rust $fixture 129
        Wait-Selection $grid 0
        Send-Key $grid 39
        Wait-Selection $grid 1
        [IO.File]::WriteAllText((Join-Path $fixture '0000.txt'),'')
        Await-View Rust $fixture 130
        Wait-Selection $grid 2
        if([Nav]::RowName($grid,3) -cne 'row0001.txt'){throw 'Live grid lost selection identity'}
        Send-Key $grid 35
        Wait-Selection $grid 129
        if([Nav]::RowName($grid,130) -cne 'zzzzTest.lnk'){throw 'Wrong shortcut selection'}
        Send-Key $grid 13
        $timer.Restart()
        while(!(Test-Path -LiteralPath (Join-Path $root 'grid.ok'))){
            if($timer.ElapsedMilliseconds -gt 5000){throw 'Grid shortcut launch timeout'}
            [Threading.Thread]::Sleep(5)
        }
        foreach($i in 1..383){[IO.File]::WriteAllText((Join-Path $fixture "more$i.txt"),'')}
        Await-View Rust $fixture 513
        if(![Nav]::IsWindowVisible($lists.Rust)){throw 'Missing list fallback above icon limit'}
        Assert-Selection 'zzzzTest.lnk'
        [IO.File]::Delete((Join-Path $fixture 'more1.txt'))
        Await-View Rust $fixture 512
        if(![Nav]::IsWindowVisible($grid)){throw 'Grid failed to recover at limit'}
        Wait-Selection $grid 511
        Write-Host 'GRID PASS accessible names, keyboard, folder history, live selection, shortcut, fallback and recovery'
    }finally{Close-Host $app}
    Test-MergedDesktop $personal $public $target
}
function Close-Host($app){
    if(!$app.HasExited){$null=$app.CloseMainWindow();if(!$app.WaitForExit(2000)){$app.Kill();$app.WaitForExit()}}
}
$trial=-1
$operation='setup'
$variant='Rust'
try{
    $null=New-Item -Type Directory -Path $child,$branch -Force
    foreach($i in 1..126){[IO.File]::WriteAllText((Join-Path $root "parent$i.txt"),'')}
    foreach($i in 1..64){[IO.File]::WriteAllText((Join-Path $child "child$i.txt"),'')}
    foreach($variant in 'Rust','ExplorerControl'){
        $exe=if($variant -eq 'Rust'){'desktop.exe'}else{'explorer-view.exe'}
        $app=Start-Process "$PSScriptRoot\$exe" -ArgumentList ('"'+$root+'" --history') -PassThru
        $apps[$variant]=$app
        $clock=[Diagnostics.Stopwatch]::StartNew()
        do{
            Start-Sleep -Milliseconds 15
            $app.Refresh()
            if($app.HasExited -or $clock.ElapsedMilliseconds -gt 8000){throw "$variant startup failed"}
        }while($app.MainWindowHandle -eq [intptr]::Zero)
        $frames[$variant]=$app.MainWindowHandle
        $lists[$variant]=if($variant -eq 'Rust'){Await-Control $app.MainWindowHandle 15}else{[intptr]::Zero}
        Await-View $variant $root 128
        if($variant -eq 'Rust'){Test-Multiple; Choose-Folder 'Child'}else{Send-Key $frames[$variant] 13}
        Await-View $variant $child 64
    }
    foreach($trial in 0..10){
        $order=if($trial%2){'Rust','ExplorerControl'}else{'ExplorerControl','Rust'}
        foreach($operation in 'Back','Forward'){
            $back=$operation -eq 'Back'
            $key=if($back){37}else{39}
            $path=if($back){$root}else{$child}
            $count=if($back){128}else{64}
            foreach($variant in $order){
                $clock=[Diagnostics.Stopwatch]::StartNew()
                Send-Key $frames[$variant] $key $true
                Await-View $variant $path $count
                $clock.Stop()
                if($back -and $variant -eq 'Rust'){Assert-Selection 'Child'}
                $rows.Add([pscustomobject]@{operation=$operation;variant=$variant;trial=$trial;ms=$clock.Elapsed.TotalMilliseconds;status='ok'})
            }
        }
    }
    $operation='updates'
    $variant='Rust'
    $trial=-1
    $idx=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'child1.txt')
    [Nav]::SelectFile($lists.Rust,$idx)
    Assert-Selection 'child1.txt'
    Measure-Updates
    $operation='multi-selection'
    $second=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'child64.txt')
    $null=[Nav]::List($lists.Rust,0x185,[intptr]1,$second)
    Assert-Marked @('child1.txt','child64.txt')
    $earlier=Join-Path $child 'AAA.txt'
    [IO.File]::WriteAllText($earlier,'')
    Await-View Rust $child 65
    Assert-Marked @('child1.txt','child64.txt')
    [IO.File]::Delete($earlier)
    Await-View Rust $child 64
    Send-Key $lists.Rust 37 $true
    Await-View Rust $root 128
    Assert-Selection 'Child'
    Send-Key $lists.Rust 39 $true
    Await-View Rust $child 64
    Assert-Marked @('child1.txt','child64.txt')
    [Nav]::SelectFile($lists.Rust,$idx)
    Write-Host 'MULTI PASS Enter guard, Escape, range, live insertion and history'
    $operation='address'
    $address=[Nav]::GetDlgItem($frames.Rust,12)
    if(![Nav]::IsWindowVisible($address)){throw 'Missing address field'}
    Assert-Address $child
    Measure-Address
    $operation='large'
    $large=Join-Path $branch 'Large'
    $null=[IO.Directory]::CreateDirectory($large)
    foreach($i in 1..2048){[IO.File]::WriteAllText((Join-Path $large ('row{0:D4}.txt' -f $i)),'')}
    $eager=Start-Process "$PSScriptRoot\eager.exe" -ArgumentList ('"'+$child+'"') -PassThru
    $apps.Eager=$eager
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 15
        $eager.Refresh()
        if($eager.HasExited -or $timer.ElapsedMilliseconds -gt 8000){throw 'Eager startup failed'}
    }while($eager.MainWindowHandle -eq [intptr]::Zero)
    $frames.Eager=$eager.MainWindowHandle
    $lists.Eager=Await-Control $frames.Eager 15
    Await-View Eager $child 64
    Measure-Address 2048
    $operation='huge'
    $huge=Join-Path $branch 'Huge'
    $null=[IO.Directory]::CreateDirectory($huge)
    foreach($i in 1..16384){[IO.File]::WriteAllText([IO.Path]::Combine($huge,('row{0:D5}.txt' -f $i)),'')}
    Measure-Address 16384
    Close-Host $apps.Eager
    Close-Host $apps.ExplorerControl
    $operation='virtual'
    Test-VirtualList
    $operation='startup'
    $startupError=$null
    try{Measure-Startup $huge}catch{
        $startupError=$_
        Write-Warning "STARTUP $($_.Exception.Message)"
    }
    [IO.Directory]::Delete($huge,$true)
    [IO.Directory]::Delete($large,$true)
    $idx=[Nav]::SendMessage($lists.Rust,0x1a2,[intptr](-1),'child1.txt')
    [Nav]::SelectFile($lists.Rust,$idx)
    Assert-Selection 'child1.txt'
    $operation='folder changes'
    Test-Changes
    $operation='address rollback'
    Test-Address
    $variant='Rust'
    $operation='recovery'
    $trial=-1
    Send-Key $lists.Rust 38 $true
    Await-View Rust $root 128
    Assert-Selection 'Child'
    # Up is a new visit, so Back goes into Child. Forward returns to the root.
    Send-Key ([Nav]::GetDlgItem($frames.Rust,6)) 13
    Await-View Rust $child 64
    Send-Key ([Nav]::GetDlgItem($frames.Rust,7)) 13
    Await-View Rust $root 128
    Choose-Folder 'Branch'
    Await-View Rust $branch 0
    Send-Key $lists.Rust 37 $true
    Await-View Rust $root 128
    Rename-Item -LiteralPath $branch -NewName 'Moved'
    Send-Key $lists.Rust 39 $true
    Await-View Rust ($root+' (destination unavailable)') 128
    Send-Key $lists.Rust 116
    Await-View Rust $root 128
    Choose-Folder 'Moved'
    Await-View Rust (Join-Path $root 'Moved') 0
    if([Nav]::IsWindowEnabled([Nav]::GetDlgItem($frames.Rust,7))){throw 'Forward stack survived a new visit'}
    Write-Host 'HISTORY PASS selection, Up, toolbar, missing destination, F5 and branch replacement'
    foreach($operation in 'Back','Forward'){
        foreach($variant in 'Rust','ExplorerControl'){
            $samples=@($rows|Where-Object {$_.trial -gt 0 -and $_.variant -eq $variant -and $_.operation -eq $operation})
            if(($samples.trial -join ',') -ne ((1..10) -join ',')){throw 'Incomplete navigation pairs'}
            $a=@($samples.ms|Sort-Object)
            Write-Host "NAVBENCH $operation $variant n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
        }
    }
    $operation='cancellation'
    $variant='Rust'
    Test-Cancellation
    $operation='first read'
    Test-FirstRead
    $operation='desktop icons'
    Test-DesktopGrid
    $operation='notifications'
    $trial=-1
    & "$PSScriptRoot/notification-test.ps1" -Root $root -Rows $rows
    $operation='file copy'
    & "$PSScriptRoot/copy-test.ps1" -Root $root -Rows $rows
    if($startupError){
        $operation='startup'
        throw $startupError
    }
}catch{
    $rows.Add([pscustomobject]@{operation=$operation;variant=$variant;trial=$trial;ms=$null;status='failed'})
    throw
}finally{
    $monitorRows|Export-Csv "$PSScriptRoot/monitor.csv" -NoTypeInformation
    $gridRows|Export-Csv "$PSScriptRoot/grid.csv" -NoTypeInformation
    $startup|Export-Csv "$PSScriptRoot/startup.csv" -NoTypeInformation
    $direct|Export-Csv "$PSScriptRoot/address.csv" -NoTypeInformation
    $updates|Export-Csv "$PSScriptRoot/folder-updates.csv" -NoTypeInformation
    $rows|Export-Csv "$PSScriptRoot/navigation.csv" -NoTypeInformation
    foreach($app in $apps.Values){Close-Host $app}
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
