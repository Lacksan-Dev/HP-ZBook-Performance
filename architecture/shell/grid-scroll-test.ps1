# Run inside grid-drag-test.ps1. Observe the actual list-view scrollbar
# independently of the Rust gesture state. Never move the system pointer.
param($Rows)
$ErrorActionPreference='Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class GridViewport {
    [StructLayout(LayoutKind.Sequential)]
    struct Info { public int size, mask, min, max, page, pos, track; }
    [DllImport("user32.dll")] static extern bool GetScrollInfo(IntPtr h,int bar,ref Info info);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr h,[Out] int[] rect);
    public static int Height(IntPtr h) {
        int[] rect=new int[4];
        if(!GetClientRect(h,rect) || rect[3]<8)throw new Exception("Invalid grid viewport");
        return rect[3];
    }
    public static int Position(IntPtr h,bool end) {
        Info info=new Info();
        info.size=Marshal.SizeOf(typeof(Info));
        info.mask=7;
        if(!GetScrollInfo(h,1,ref info) || info.max-info.min+1<=info.page)
            throw new Exception("Expected a scrollable icon grid");
        return end ? info.max-Math.Max(0,info.page-1) : info.pos;
    }
}
'@
function Wait-Offset([int]$goal){
    $clock=[Diagnostics.Stopwatch]::StartNew()
    while(($pos=[GridViewport]::Position($grid,$false)) -ne $goal){
        if($clock.ElapsedMilliseconds -gt 8000){throw "Grid stopped at $pos before $goal"}
        [Threading.Thread]::Sleep(5)
    }
}

# Five existing icons include the undo directory and the Public pair.
foreach($i in 1..122){[IO.File]::WriteAllText((Join-Path $localRoot ('row{0:D4}.txt' -f $i)),'')}
$last=Join-Path $localRoot 'zzEnd'
$null=[IO.Directory]::CreateDirectory($last)
Await-View Rust $localRoot 128
Send-Key $grid 36
Wait-Selection $grid 0
Wait-Status '128 items'
Wait-Offset 0
$height=[GridViewport]::Height($grid)
$bottom=[GridViewport]::Position($grid,$true)
$down=(($height-2) -shl 16) + 2
$up=(1 -shl 16) + 2
$middle=(([int]($height/2)) -shl 16) + 2
$sourcePoint=Icon-Point 0 'Alpha.bin'
foreach($trial in 0..10){
    $status='failed'
    $timer=[Diagnostics.Stopwatch]::new()
    try{
        Post-Grid 0x201 1 $sourcePoint
        $timer.Start()
        Post-Grid 0x200 1 $down
        while([GridViewport]::Position($grid,$false) -eq 0){
            if($timer.ElapsedMilliseconds -gt 3000){$status='timeout';throw 'No downward drag movement'}
            [Threading.Thread]::Sleep(1)
        }
        $timer.Stop()
        if($timer.ElapsedMilliseconds -lt 160){throw 'Missing edge dwell'}
        if($trial -eq 0){
            Post-Grid 0x200 1 $middle
            [Threading.Thread]::Sleep(100)
            $paused=[GridViewport]::Position($grid,$false)
            [Threading.Thread]::Sleep(320)
            if($paused -ne [GridViewport]::Position($grid,$false)){throw 'Interior continued scrolling'}
            Post-Grid 0x200 1 $down
            Wait-Offset $bottom
        }
        Post-Grid 0x200 1 $up
        Wait-Offset 0
        Send-Key $grid 27
        Wait-Status 'Drop cancelled'
        $status='ok'
    }finally{
        $timer.Stop()
        $Rows.Add([pscustomobject]@{operation='GridScroll';variant='Rust';trial=$trial;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
    }
}
Post-Grid 0x201 1 $sourcePoint
Post-Grid 0x200 1 $down
Wait-Status 'Choose a personal folder'
Send-Key $grid 27
Wait-Status 'Drop cancelled'
[Threading.Thread]::Sleep(400)
if([GridViewport]::Position($grid,$false) -ne 0 -or [IO.Directory]::GetFileSystemEntries($last).Length){throw 'Cancelled scroll changed fixture'}

Post-Grid 0x201 1 $sourcePoint
Post-Grid 0x200 1 $down
Wait-Offset $bottom
$endPoint=Icon-Point 127 'zzEnd'
Post-Grid 0x200 1 $endPoint
Wait-Status 'Release to copy'
if([Nav]::List($grid,0x102c,[intptr]127,[intptr]8).ToInt32() -ne 8){throw 'Offscreen highlight mismatch'}
Post-Grid 0x202 0 $endPoint
Wait-Status '1 copied'
if([IO.Directory]::GetFileSystemEntries($last).Length -ne 1 -or !(Test-DropBytes)){throw 'Wrong scroll destination'}
foreach($p in $localRoot,$last){
    if([Convert]::ToBase64String([IO.File]::ReadAllBytes((Join-Path $p 'Alpha.bin'))) -cne $bytes['Alpha.bin']){throw 'Scrolled copy bytes'}
}
$a=@($Rows|Where-Object {$_.operation -eq 'GridScroll' -and $_.trial -gt 0}|ForEach-Object {$_.ms}|Sort-Object)
Write-Host "SCROLL PASS pause, reverse, Escape and offscreen copy. First movement n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
