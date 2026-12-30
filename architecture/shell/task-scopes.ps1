# Disposable runner only. Two native shell frames and one generated WinForms task.
# The scope_probe builds replace physical monitor boundaries with a local split.
$ErrorActionPreference='Stop'
Set-Location $PSScriptRoot
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies 'Accessibility.dll' -TypeDefinition @'
using System;
using System.Text;
using System.Collections.Generic;
using System.Runtime.InteropServices;
public static class Scope {
 delegate bool Visitor(IntPtr h,IntPtr data);
 [DllImport("user32.dll")] static extern bool EnumWindows(Visitor f,IntPtr data);
 [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h,out uint pid);
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr h,int id);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
 [DllImport("user32.dll")] public static extern bool IsWindowEnabled(IntPtr h);
 [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr GetProp(IntPtr h,string name);
 [DllImport("user32.dll",EntryPoint="SendMessageTimeoutW",CharSet=CharSet.Unicode,ExactSpelling=true)]
 static extern IntPtr Read(IntPtr h,int msg,IntPtr w,StringBuilder text,uint flags,uint ms,out IntPtr result);
 [DllImport("user32.dll",EntryPoint="SendMessageW")] public static extern IntPtr List(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h,out Rect r);
 [StructLayout(LayoutKind.Sequential)] struct Rect {public int x,y,right,bottom;}
 [StructLayout(LayoutKind.Sequential)] struct GuiInfo {
  public int size,flags;
  public IntPtr active,focus,capture,menu,move,caret;
  public Rect bounds;
 }
 [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread,ref GuiInfo info);
 [DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
 public static int Focus(IntPtr frame){
  uint pid;
  uint thread=GetWindowThreadProcessId(frame,out pid);
  GuiInfo info=new GuiInfo();
  info.size=Marshal.SizeOf(typeof(GuiInfo));
  if(thread==0 || !GetGUIThreadInfo(thread,ref info))return -1;
  if(info.focus==IntPtr.Zero)return 0;
  int id=GetDlgCtrlID(info.focus);
  return GetDlgItem(frame,id)==info.focus?id:-2;
 }
 [DllImport("oleacc.dll")] static extern int AccessibleObjectFromWindow(IntPtr h,uint id,ref Guid iid,[MarshalAs(UnmanagedType.Interface)] out Accessibility.IAccessible a);
 public static bool AccessibleButton(IntPtr button,string name){
  Guid iid=typeof(Accessibility.IAccessible).GUID;
  Accessibility.IAccessible a;
  Marshal.ThrowExceptionForHR(AccessibleObjectFromWindow(button,0xfffffffc,ref iid,out a));
  try {return (int)a.get_accRole(0)==0x2b && a.get_accName(0)==name;}
  finally {Marshal.ReleaseComObject(a);}
 }
 public static int Left(IntPtr h){Rect r; if(!GetWindowRect(h,out r))throw new Exception("Missing frame"); return r.x;}
 public static IntPtr[] Frames(uint pid){
  var found=new List<IntPtr>();
  EnumWindows(delegate(IntPtr h,IntPtr unused){
    uint p; GetWindowThreadProcessId(h,out p);
    if(p==pid && IsWindowVisible(h) && GetDlgItem(h,24)!=IntPtr.Zero) found.Add(h);
    return true;
  },IntPtr.Zero);
  found.Sort((a,b)=>Left(a).CompareTo(Left(b)));
  return found.ToArray();
 }
 [DllImport("user32.dll",EntryPoint="SendMessageW",CharSet=CharSet.Unicode,ExactSpelling=true)]
 public static extern IntPtr SetText(IntPtr h,int msg,IntPtr w,string value);
 [DllImport("user32.dll")] static extern int GetSysColor(int index);
 public static bool Contrast(IntPtr frame,bool requested,bool forced){
  var check=GetDlgItem(frame,35);
  var grid=GetDlgItem(frame,14);
  int bg=requested&&!forced?0:GetSysColor(5), fg=requested&&!forced?0xffffff:GetSysColor(8);
  return check!=IntPtr.Zero && grid!=IntPtr.Zero && IsWindowEnabled(check)!=forced &&
    List(check,0xf0,IntPtr.Zero,IntPtr.Zero).ToInt32()==((requested||forced)?1:0) &&
    List(grid,0x1000,IntPtr.Zero,IntPtr.Zero).ToInt32()==bg &&
    List(grid,0x1023,IntPtr.Zero,IntPtr.Zero).ToInt32()==fg &&
    List(grid,0x1025,IntPtr.Zero,IntPtr.Zero).ToInt32()==bg;
 }
 public static bool Quiet(IntPtr[] frames,bool enabled){
  foreach(var frame in frames){
   var check=GetDlgItem(frame,31);
   if(check==IntPtr.Zero || List(check,0xf0,IntPtr.Zero,IntPtr.Zero).ToInt32()!=(enabled?1:0)
     || Text(GetDlgItem(frame,25))!=(enabled?"Quiet (F9)":"Alerts (0)"))return false;
  }
  return true;
 }
 public static string Text(IntPtr h){
  var buf=new StringBuilder(256);
  IntPtr n;
  if(Read(h,13,(IntPtr)buf.Capacity,buf,2,2000,out n)==IntPtr.Zero)throw new Exception("Task button timeout");
  return buf.ToString();
 }
 public static bool Folder(IntPtr frame,string path,int count){
  IntPtr list=GetDlgItem(frame,15);
  return IsWindowVisible(list) && String.Equals(Text(frame),"Lacksan | "+path,StringComparison.OrdinalIgnoreCase)
   && List(list,0x18b,IntPtr.Zero,IntPtr.Zero).ToInt32()==count;
 }
 public static bool Matched(IntPtr[] frames,int side){
  for(int i=0;i<2;i++){
    IntPtr button=GetDlgItem(frames[i],20);
    if(IsWindowEnabled(button)!=(i==side) || Text(button)!=(i==side?"1  ScopeLab-Move":""))return false;
    if(IsWindowEnabled(GetDlgItem(frames[i],21)) || Text(GetDlgItem(frames[i],24))!="All (1)")return false;
  }
  return true;
 }
}
'@
function Await-State($name,[scriptblock]$check){
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do{
        [Windows.Forms.Application]::DoEvents()
        if(& $check){return}
        [Threading.Thread]::Sleep(5)
    }while($timer.ElapsedMilliseconds -lt 6000)
    foreach($entry in $apps.GetEnumerator()){
        if($entry.Value.HasExited){Write-Host "SCOPE $($entry.Key) exit=$($entry.Value.ExitCode)";continue}
        $live=[Scope]::Frames($entry.Value.Id)
        Write-Host "SCOPE $($entry.Key) frames=$($live.Length)"
        foreach($window in $live){
            $states=foreach($id in 9,14,20,24,35){
                $child=[Scope]::GetDlgItem($window,$id)
                "$id=$([Scope]::IsWindowVisible($child))/$([Scope]::IsWindowEnabled($child))"
            }
            $gridHandle=[Scope]::GetDlgItem($window,14)
            if($gridHandle -ne [intptr]::Zero){
                $colors=foreach($message in 0x1000,0x1023,0x1025){
                    [Scope]::List($gridHandle,$message,[intptr]::Zero,[intptr]::Zero).ToInt32()
                }
                Write-Host "SCOPE grid bg/fg/text-bg=$colors"
            }
            Write-Host "SCOPE controls=$states focus=$([Scope]::Focus($window)) scans=$([Scope]::GetProp($window,'Lacksan.Test.Scans'))"
        }
    }
    throw "Scope timeout during $name"
}
function Send-To($h,$msg,$key){
    if(![Scope]::PostMessage($h,$msg,[intptr]$key,[intptr]1)){throw 'Scope message failed'}
}
function Set-Drawer($frame,[bool]$open){
    $list=[Scope]::GetDlgItem($frame,27)
    if($open){Send-To ([Scope]::GetDlgItem($frame,25)) 256 13}
    else{Send-To $list 256 27}
    Await-State 'drawer visibility' {[Scope]::IsWindowVisible($list) -eq $open}
}
function Move-Focus($frame,$from,$key,$to){
    if([Scope]::Focus($frame) -ne $from){throw "Unexpected focus before $from to $to"}
    Send-To ([Scope]::GetDlgItem($frame,$from)) 256 $key
    Await-State "focus $from to $to" {[Scope]::Focus($frame) -eq $to}
}
function Test-Focus($frame){
    $grid=[Scope]::GetDlgItem($frame,14)
    $all=[Scope]::GetDlgItem($frame,24)
    # Hide keyboard cues in this frame only. F6 must reveal them again.
    $null=[Scope]::List($frame,0x127,[intptr]0x10001,[intptr]::Zero)
    Await-State 'initial grid focus' {[Scope]::Focus($frame) -eq 14}
    foreach($trial in 0..20){
        $status='failed'
        $timer=[Diagnostics.Stopwatch]::StartNew()
        try {
            Send-To $grid 256 0x75
            Await-State 'grid to All' {[Scope]::Focus($frame) -eq 24}
            $timer.Stop()
            if([Scope]::List($all,0x129,[intptr]::Zero,[intptr]::Zero).ToInt32() -band 1){throw 'Hidden keyboard cues'}
            Move-Focus $frame 24 0x75 4
            Move-Focus $frame 4 0x75 14
            $status='ok'
        } finally {
            $timer.Stop()
            $rows.Add([pscustomobject]@{variant='focus';trial=$trial;side=0;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
    $a=@($rows|Where-Object {$_.variant -eq 'focus' -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 20){throw 'Missing focus samples'}
    Write-Host "FOCUS grid to All n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    Move-Focus $frame 14 0x75 24
    Move-Focus $frame 24 9 25
    Move-Focus $frame 25 13 27
    Move-Focus $frame 27 0x75 4
    if(![Scope]::AccessibleButton([Scope]::GetDlgItem($frame,4),'Up')){throw 'Up accessibility'}
    Move-Focus $frame 4 9 1
    Move-Focus $frame 1 9 2
    Move-Focus $frame 2 9 3
    Move-Focus $frame 3 9 5
    Move-Focus $frame 5 9 4
    Move-Focus $frame 4 0x75 14
    Move-Focus $frame 14 0x75 24
    Move-Focus $frame 24 0x75 27
    Move-Focus $frame 27 27 14
    Move-Focus $frame 14 9 12
    # F6 inside the edit stays available for conversion. Follow with Tab
    # to return to the grid without changing the current destination.
    Send-To ([Scope]::GetDlgItem($frame,12)) 256 0x75
    Move-Focus $frame 12 9 14
    $null=[Scope]::List($all,0xf5,[intptr]::Zero,[intptr]::Zero)
    Await-State 'native All click' {[Scope]::Text($frame) -eq 'Lacksan | Windows' -and [Scope]::Focus($frame) -eq 9}
    Move-Focus $frame 9 0x75 24
    Move-Focus $frame 24 0x75 1
    Write-Host 'FOCUS PASS native cues, toolbar role and name, disabled skips, open drawer, grid, task list and native click'
}
function Close-Frames($app){
    if(!$app.HasExited){
        foreach($h in [Scope]::Frames($app.Id)){Send-To $h 16 0}
        if(!$app.WaitForExit(4000)){$app.Kill();throw 'Scope process failed to exit'}
    }
}
$root=Join-Path $env:TEMP ('Scope-'+[guid]::NewGuid())
$argument='--per-monitor "'+$root+'"'
$rows=[Collections.Generic.List[object]]::new()
$apps=@{}
$frames=@{}
$form=New-Object Windows.Forms.Form
$variants='local-events','local-poll'
try {
    $null=[IO.Directory]::CreateDirectory((Join-Path $root 'Child'))
    $native=Start-Process "$PSScriptRoot\desktop.exe" -ArgumentList $argument -PassThru
    $apps.native=$native
    $count=[Windows.Forms.Screen]::AllScreens.Length
    Await-State 'native display count' {
        $views=[Scope]::Frames($native.Id)
        if($views.Length -ne $count){return $false}
        foreach($h in $views){if(![Scope]::IsWindowVisible([Scope]::GetDlgItem($h,14))){return $false}}
        return $true
    }
    $primary=([Scope]::Frames($native.Id))[0]
    Test-Focus $primary
    Close-Frames $native
    Write-Host "SCOPE native preview frames=$count"
    foreach($v in $variants){
        $app=Start-Process "$PSScriptRoot\$v.exe" -ArgumentList $argument -PassThru
        $apps[$v]=$app
        Await-State "$v two desktop grids" {
            $views=[Scope]::Frames($app.Id)
            if($views.Length -ne 2){return $false}
            foreach($h in $views){if(![Scope]::IsWindowVisible([Scope]::GetDlgItem($h,14))){return $false}}
            return $true
        }
        $frames[$v]=[Scope]::Frames($app.Id)
        foreach($h in $frames[$v]){
            $expected=if($v -eq 'local-events'){2}else{1}
            if([Scope]::GetProp($h,'Lacksan.Test.Mode').ToInt32() -ne $expected){throw 'Scope update mode mismatch'}
        }
    }
    # Create one unread group on the left only. The right drawer must be
    # able to silence the left badge without copying its history or draft.
    $pair=$frames['local-events']
    $other=$frames['local-poll']
    Await-State 'initial alert state' {[Scope]::Quiet($pair,$false) -and [Scope]::Quiet($other,$false)}
    $address=[Scope]::GetDlgItem($pair[0],12)
    $draft=Join-Path $root 'Absent'
    if([Scope]::SetText($address,12,[intptr]::Zero,$draft) -eq [intptr]::Zero){throw 'Address fixture failed'}
    Send-To $address 256 13
    Await-State 'one local alert' {[Scope]::Text([Scope]::GetDlgItem($pair[0],25)) -eq 'Alerts (1)'}
    Set-Drawer $pair[1] $true
    $leftInbox=[Scope]::GetDlgItem($pair[0],27)
    $rightInbox=[Scope]::GetDlgItem($pair[1],27)
    foreach($trial in 0..20){
        $side=if($trial%4 -in 0,1){1}else{0}
        $enabled=($trial%2 -eq 0)
        $check=[Scope]::GetDlgItem($pair[$side],31)
        $status='failed'
        $timer=[Diagnostics.Stopwatch]::StartNew()
        try {
            Send-To $check 256 13
            Await-State "quiet sync $trial" {[Scope]::Quiet($pair,$enabled)}
            $timer.Stop()
            if(![Scope]::Quiet($other,$false)){throw 'Preference crossed processes'}
            if($trial -eq 0){
                if([Scope]::IsWindowVisible($leftInbox)){throw 'Remote change opened drawer'}
                Set-Drawer $pair[0] $true
            }
            if([Scope]::List($leftInbox,0x18b,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 1 -or
               [Scope]::List($leftInbox,0x188,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0 -or
               [Scope]::List($rightInbox,0x18b,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0 -or
               [Scope]::Text($address) -ne $draft){throw 'Alert history, selection or draft changed'}
            $status='ok'
        } finally {
            $timer.Stop()
            $rows.Add([pscustomobject]@{variant='quiet-sync';trial=$trial;side=$side;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
    $a=@($rows|Where-Object {$_.variant -eq 'quiet-sync' -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 20){throw 'Missing quiet samples'}
    Write-Host "SETTINGS simulated quiet-sync n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    # Only scope_probe understands 0x807e. No machine-wide changes or broadcasts.
    foreach($h in ($pair+$other)){Send-To $h 0x807e 2}
    Await-State 'native palette' {
        foreach($h in ($pair+$other)){if(![Scope]::Contrast($h,$false,$false)){return $false}}
        return $true
    }
    foreach($trial in 0..20){
        $side=if($trial%4 -in 0,1){1}else{0}
        $enabled=($trial%2 -eq 0)
        $check=[Scope]::GetDlgItem($pair[$side],35)
        $status='failed'
        $timer=[Diagnostics.Stopwatch]::StartNew()
        try {
            Send-To $check 256 13
            Await-State "contrast $trial" {
                [Scope]::Contrast($pair[0],$enabled,$false) -and [Scope]::Contrast($pair[1],$enabled,$false)
            }
            $timer.Stop()
            if(![Scope]::Contrast($other[0],$false,$false) -or ![Scope]::Contrast($other[1],$false,$false) -or
               ![Scope]::Quiet($pair,$true) -or [Scope]::Text($address) -ne $draft -or
               [Scope]::List($leftInbox,0x188,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0){
                throw 'Contrast changed another session, quiet state, draft or selection'
            }
            $status='ok'
        } finally {
            $timer.Stop()
            $rows.Add([pscustomobject]@{variant='contrast';trial=$trial;side=$side;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
    $a=@($rows|Where-Object {$_.variant -eq 'contrast' -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 20){throw 'Missing contrast samples'}
    Write-Host "CONTRAST simulated n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    $check=[Scope]::GetDlgItem($pair[0],35)
    Send-To $pair[0] 0x807e 1
    Await-State 'system contrast override' {
        [Scope]::Contrast($pair[0],$true,$true) -and [Scope]::Contrast($pair[1],$true,$false)
    }
    Send-To $check 256 13
    Send-To $pair[0] 0x807e 2
    Await-State 'session contrast restored' {
        [Scope]::Contrast($pair[0],$true,$false) -and [Scope]::Contrast($pair[1],$true,$false)
    }
    $grid=[Scope]::GetDlgItem($pair[0],14)
    foreach($signal in 0x15,0x31a){
        $null=[Scope]::List($grid,0x1024,[intptr]::Zero,[intptr]0x123456)
        if([Scope]::Contrast($pair[0],$true,$false)){throw 'Color fixture failed'}
        $null=[Scope]::List($pair[0],$signal,[intptr]::Zero,[intptr]::Zero)
        Await-State "refresh $signal" {[Scope]::Contrast($pair[0],$true,$false)}
    }
    $null=[Scope]::List($check,0xf5,[intptr]::Zero,[intptr]::Zero)
    Await-State 'contrast off by click' {
        [Scope]::Contrast($pair[0],$false,$false) -and [Scope]::Contrast($pair[1],$false,$false)
    }
    foreach($h in ($pair+$other)){Send-To $h 0x807e 0}
    Write-Host 'CONTRAST PASS simulated override, restoration, theme and color refresh, session isolation'
    foreach($h in $pair){Set-Drawer $h $false}
    Send-To $address 256 27
    Await-State 'restore address' {[Scope]::Text($address) -eq $root}
    $form.Text='ScopeLab-Move'
    $form.StartPosition='Manual'
    $form.Left=45
    $form.Top=90
    $form.Show()
    foreach($v in $variants){Await-State 'initial local task' { [Scope]::Matched($frames[$v],0) }}
    # Move keyboard focus onto the only local task before it leaves the display.
    $leftFrame=$pair[0]
    Await-State 'restored grid focus' {[Scope]::Focus($leftFrame) -eq 14}
    Move-Focus $leftFrame 14 0x75 24
    Move-Focus $leftFrame 24 9 25
    Move-Focus $leftFrame 25 9 20
    # One frame opens the global list while its sibling remains on the grid.
    $lists=@{}
    foreach($v in $variants){
        $pair=$frames[$v]
        Send-To ([Scope]::GetDlgItem($pair[1],24)) 256 13
        $list=[Scope]::GetDlgItem($pair[1],9)
        Await-State 'global list' {
            [Scope]::IsWindowVisible($list) -and [Scope]::List($list,0x18b,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq 1
        }
        $null=[Scope]::List($list,0x186,[intptr]::Zero,[intptr]::Zero)
        $lists[$v]=$list
    }
    $pair=$frames['local-events']
    foreach($trial in 0..20){
        $side=1-($trial%2)
        $left=if($side){410}else{45}
        $order=if($trial%2){'local-events','local-poll'}else{'local-poll','local-events'}
        $seen=@{}
        [Threading.Thread]::Sleep(15+(($trial*71)%370))
        $timer=[Diagnostics.Stopwatch]::StartNew()
        $form.Left=$left
        do {
            [Windows.Forms.Application]::DoEvents()
            foreach($v in $order){
                if(!$seen.ContainsKey($v) -and [Scope]::Matched($frames[$v],$side)){$seen[$v]=$timer.Elapsed.TotalMilliseconds}
            }
            if($seen.Count -eq 2){break}
            [Threading.Thread]::Sleep(3)
        }while($timer.ElapsedMilliseconds -lt 3000)
        foreach($v in $variants){
            $rows.Add([pscustomobject]@{variant=$v;trial=$trial;side=$side;ms=$seen[$v];status=$(if($seen.ContainsKey($v)){'ok'}else{'timeout'})})
        }
        if($seen.Count -ne 2){throw "Scope move timeout trial=$trial variants=$($seen.Keys -join ',')"}
        if($trial -eq 0){
            Await-State 'vacated task returns focus to All' {[Scope]::Focus($leftFrame) -eq 24}
            Write-Host 'FOCUS PASS vacated slot fallback on simulated displays'
        }
        foreach($list in $lists.Values){
            if([Scope]::List($list,0x188,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0){throw 'Global selection lost'}
        }
    }
    foreach($v in $variants){
        $a=@($rows|Where-Object {$_.variant -eq $v -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 20){throw 'Missing paired movement samples'}
        Write-Host "SCOPE simulated $v n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    }
    if(![Scope]::IsWindowVisible([Scope]::GetDlgItem($pair[0],14))){throw 'Sibling view changed'}
    $form.WindowState='Minimized'
    Await-State 'minimized task' {[Scope]::IsIconic($form.Handle) -and [Scope]::Matched($pair,0)}
    Send-To ([Scope]::GetDlgItem($pair[0],20)) 256 13
    Await-State 'local task restore' {![Scope]::IsIconic($form.Handle)}
    # Keep a live global selection on the surviving frame. Probe-only messages
    # adjust enumeration within this process and dispatch WM_DISPLAYCHANGE.
    $owner=$apps['local-events'].Id
    $stable=$pair[0]
    $identified=[Scope]::GetProp($stable,'Lacksan.Test.Identified').ToInt32()
    Write-Host "IDENTITY native unique interfaces=$identified displays=$count"
    Send-To ([Scope]::GetDlgItem($stable,24)) 256 13
    $saved=[Scope]::GetDlgItem($stable,9)
    Await-State 'surviving list' {
        [Scope]::IsWindowVisible($saved) -and [Scope]::List($saved,0x18b,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq 1
    }
    $null=[Scope]::List($saved,0x186,[intptr]::Zero,[intptr]::Zero)
    Send-To $stable 0x807d 0
    [Threading.Thread]::Sleep(350)
    if([Scope]::Frames($owner).Length -ne 2){throw 'Empty enumeration removed previews'}
    foreach($trial in 0..10){
        foreach($expected in 1,2){
            $op=if($expected -eq 1){'disconnect'}else{'reconnect'}
            $timer=[Diagnostics.Stopwatch]::StartNew()
            $status='failed'
            try {
                Send-To $stable 0x807d $expected
                Send-To $stable 0x807d $expected
                Await-State "$op $trial" {
                    $live=[Scope]::Frames($owner)
                    if($live.Length -ne $expected -or $live[0] -ne $stable){return $false}
                    if($expected -eq 1){return $true}
                    [Scope]::IsWindowVisible([Scope]::GetDlgItem($live[1],14)) -and [Scope]::Matched($live,1)
                }
                $timer.Stop()
                if([Scope]::GetDlgItem($stable,9) -ne $saved -or ![Scope]::IsWindowVisible($saved) -or
                   [Scope]::List($saved,0x188,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0){
                    throw 'Surviving selection changed'
                }
                $status='ok'
            } finally {
                $rows.Add([pscustomobject]@{variant=$op;trial=$trial;side=1;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($op in 'disconnect','reconnect'){
        $a=@($rows|Where-Object {$_.variant -eq $op -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Missing topology samples'}
        Write-Host "TOPOLOGY simulated $op n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
    $pair=[Scope]::Frames($owner)
    Await-State 'quiet inherited after reconnect' {[Scope]::Quiet($pair,$true)}
    Set-Drawer $pair[1] $true
    Send-To ([Scope]::GetDlgItem($pair[1],31)) 256 13
    Await-State 'resume alerts from replacement' {[Scope]::Quiet($pair,$false)}
    Set-Drawer $pair[1] $false
    if(![Scope]::Quiet($other,$false) -or
        [Scope]::List($saved,0x188,[intptr]::Zero,[intptr]::Zero).ToInt32() -ne 0){throw 'Quiet rollback changed sibling state'}
    Write-Host 'SETTINGS PASS hidden badge, isolated history, draft, selection, independent process, reconnect and rollback'
    # Navigate the right preview into a child, visit a second folder and go
    # Back so both directions of history must survive a replacement window.
    $childPath=Join-Path $root 'Child'
    $nextPath=Join-Path $childPath 'zz-next'
    $inserted=Join-Path $childPath 'a-inserted'
    $null=[IO.Directory]::CreateDirectory($nextPath)
    $null=[IO.Directory]::CreateDirectory((Join-Path $childPath 'b-selected'))
    $right=([Scope]::Frames($owner))[1]
    $grid=[Scope]::GetDlgItem($right,14)
    Send-To $grid 256 36
    Await-State 'select child' {[Scope]::List($grid,0x100c,[intptr](-1),[intptr]2).ToInt32() -eq 0}
    Send-To $grid 256 13
    Await-State 'open child' {[Scope]::Folder($right,$childPath,2)}
    $items=[Scope]::GetDlgItem($right,15)
    $null=[Scope]::List($items,0x185,[intptr]1,[intptr]1)
    Send-To $items 256 13
    Await-State 'open forward destination' {[Scope]::Folder($right,$nextPath,0)}
    Send-To ([Scope]::GetDlgItem($right,6)) 256 13
    Await-State 'before detach' {[Scope]::Folder($right,$childPath,2)}
    $null=[Scope]::List($items,0x185,[intptr]::Zero,[intptr](-1))
    $null=[Scope]::List($items,0x185,[intptr]1,[intptr]::Zero)

    foreach($trial in 0..10){
        $status='failed'
        $timer=[Diagnostics.Stopwatch]::new()
        try {
            Send-To $stable 0x807d 1
            Await-State 'detach child' {[Scope]::Frames($owner).Length -eq 1}
            # Shift the selected directory between rows 0 and 1 while detached.
            $index=1-($trial%2)
            if($index){$null=[IO.Directory]::CreateDirectory($inserted)}
            else{[IO.Directory]::Delete($inserted)}
            $timer.Start()
            Send-To $stable 0x807d 2
            Await-State "resume $trial" {
                $live=[Scope]::Frames($owner)
                if($live.Length -ne 2 -or $live[0] -ne $stable){return $false}
                [Scope]::Folder($live[1],$childPath,(2+$index)) -and
                    [Scope]::List([Scope]::GetDlgItem($live[1],15),0x187,[intptr]$index,[intptr]::Zero).ToInt32() -eq 1 -and
                    [Scope]::IsWindowEnabled([Scope]::GetDlgItem($live[1],6)) -and
                    [Scope]::IsWindowEnabled([Scope]::GetDlgItem($live[1],7)) -and [Scope]::Matched($live,1)
            }
            $timer.Stop()
            $status='ok'
        } finally {
            $rows.Add([pscustomobject]@{variant='resume';trial=$trial;side=1;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
    $a=@($rows|Where-Object {$_.variant -eq 'resume' -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Missing resume samples'}
    Write-Host "RESUME simulated n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    # Same panel, alternating work area. Check actual replacement frame bounds
    # and the selected row as well as both directions of folder history.
    $originalX=[Scope]::Left(([Scope]::Frames($owner))[1])
    foreach($trial in 0..10){
        $timer=[Diagnostics.Stopwatch]::new()
        $status='failed'
        try {
            Send-To $stable 0x807d 1
            Await-State 'detach before layout change' {[Scope]::Frames($owner).Length -eq 1}
            $layout=3-($trial%2)
            $timer.Start()
            Send-To $stable 0x807d $layout
            Await-State "changed bounds $trial" {
                $live=[Scope]::Frames($owner)
                if($live.Length -ne 2 -or $live[0] -ne $stable){return $false}
                $x=[Scope]::Left($live[1])
                if(($layout -eq 3 -and $x -le $originalX) -or ($layout -eq 2 -and $x -ne $originalX)){return $false}
                [Scope]::Folder($live[1],$childPath,3) -and
                    [Scope]::List([Scope]::GetDlgItem($live[1],15),0x187,[intptr]1,[intptr]::Zero).ToInt32() -eq 1 -and
                    [Scope]::IsWindowEnabled([Scope]::GetDlgItem($live[1],6)) -and
                    [Scope]::IsWindowEnabled([Scope]::GetDlgItem($live[1],7)) -and [Scope]::Matched($live,1)
            }
            $timer.Stop()
            $status='ok'
        } finally {
            $rows.Add([pscustomobject]@{variant='resume-layout';trial=$trial;side=1;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
        }
    }
    $a=@($rows|Where-Object {$_.variant -eq 'resume-layout' -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 10){throw 'Missing changed layout samples'}
    Write-Host "IDENTITY simulated changed bounds n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"

    # Replace the right panel at identical coordinates. Its predecessor's
    # history must remain available only to the original interface.
    Send-To $stable 0x807d 1
    Await-State 'remove original' {[Scope]::Frames($owner).Length -eq 1}
    Send-To $stable 0x807d 5
    Await-State 'replacement starts fresh' {
        $live=[Scope]::Frames($owner)
        $live.Length -eq 2 -and [Scope]::IsWindowVisible([Scope]::GetDlgItem($live[1],14)) -and
            ![Scope]::IsWindowEnabled([Scope]::GetDlgItem($live[1],6))
    }
    Send-To $stable 0x807d 1
    Await-State 'remove replacement' {[Scope]::Frames($owner).Length -eq 1}
    Send-To $stable 0x807d 3
    Await-State 'recover original' {
        $live=[Scope]::Frames($owner)
        $live.Length -eq 2 -and [Scope]::Folder($live[1],$childPath,3)
    }
    $right=([Scope]::Frames($owner))[1]
    foreach($layout in 4,2){
        $leftIndex=if($layout -eq 4){1}else{0}
        Send-To $stable 0x807d $layout
        Await-State "live swap $layout" {
            $live=[Scope]::Frames($owner)
            $live.Length -eq 2 -and $live[$leftIndex] -eq $stable -and $live[1-$leftIndex] -eq $right -and
                [Scope]::Folder($right,$childPath,3) -and [Scope]::Matched($live,1) -and
                [Scope]::List([Scope]::GetDlgItem($right,15),0x187,[intptr]1,[intptr]::Zero).ToInt32() -eq 1 -and
                [Scope]::List($saved,0x188,[intptr]::Zero,[intptr]::Zero).ToInt32() -eq 0
        }
    }
    Write-Host 'IDENTITY PASS same-coordinate replacement, restored original and live swaps with local task routing'
    Send-To ([Scope]::GetDlgItem($right,7)) 256 13
    Await-State 'restored forward' {[Scope]::Folder($right,$nextPath,0)}
    Send-To $stable 0x807d 1
    Await-State 'detach before deletion' {[Scope]::Frames($owner).Length -eq 1}
    [IO.Directory]::Delete($nextPath)
    Send-To $stable 0x807d 2
    Await-State 'missing resumed destination' {
        $live=[Scope]::Frames($owner)
        $live.Length -eq 2 -and [Scope]::Folder($live[1],"$nextPath (unavailable)",0)
    }
    $right=([Scope]::Frames($owner))[1]
    Send-To ([Scope]::GetDlgItem($right,6)) 256 13
    Await-State 'recover via back' {
        [Scope]::Folder($right,$childPath,2) -and
            [Scope]::List([Scope]::GetDlgItem($right,15),0x187,[intptr]1,[intptr]::Zero).ToInt32() -eq 1
    }
    Send-To ([Scope]::GetDlgItem($right,6)) 256 13
    Await-State 'recover desktop selection' {
        $grid=[Scope]::GetDlgItem($right,14)
        [Scope]::IsWindowVisible($grid) -and [Scope]::List($grid,0x100c,[intptr](-1),[intptr]2).ToInt32() -eq 0
    }
    Write-Host 'RESUME PASS reordered rows, Forward, missing folder, Back and desktop selection'
    $pair=[Scope]::Frames($owner)
    Send-To ([Scope]::GetDlgItem($pair[1],24)) 256 13
    Await-State 'reconnected global list' {[Scope]::IsWindowVisible([Scope]::GetDlgItem($pair[1],9))}
    Send-To $pair[0] 16 0
    Await-State 'independent close' {[Scope]::Frames($apps['local-events'].Id).Length -eq 1}
    Send-To $pair[1] 0x807d 2
    [Threading.Thread]::Sleep(350)
    if([Scope]::Frames($owner).Length -ne 1){throw 'Manually closed preview reopened'}
    Write-Host 'TOPOLOGY PASS empty scan, duplicate events, surviving selection, local tasks and manual close'
    Send-To ([Scope]::GetDlgItem($pair[1],1)) 256 13
    Await-State 'surviving desktop' {[Scope]::IsWindowVisible([Scope]::GetDlgItem($pair[1],14))}
    Write-Host 'SCOPE PASS local slots, independent views, global selection, restore and sibling close'

    # Use a separate profile outside the listing. Save once from a simulated
    # display, then restart the uninstrumented release build for each sample.
    foreach($app in $apps.Values){Close-Frames $app}
    $profileDir=Join-Path $root 'Settings fixture'
    $marker=Join-Path $profileDir 'lacksan-quiet-v1'
    $listing=Join-Path $root 'Listing'
    $null=[IO.Directory]::CreateDirectory($profileDir)
    $null=[IO.Directory]::CreateDirectory($listing)
    foreach($i in 1..128){[IO.File]::WriteAllText((Join-Path $listing ('item{0:D3}.txt' -f $i)),'')}
    $prefix='--profile "'+$profileDir+'" '
    $plain='"'+$listing+'"'
    $apps.profile=Start-Process "$PSScriptRoot\local-events.exe" -ArgumentList ($prefix+'--per-monitor '+$plain) -PassThru
    Await-State 'profile grids' {
        $views=[Scope]::Frames($apps.profile.Id)
        $views.Length -eq 2 -and [Scope]::Quiet($views,$false) -and
            [Scope]::IsWindowVisible([Scope]::GetDlgItem($views[0],14)) -and
            [Scope]::IsWindowVisible([Scope]::GetDlgItem($views[1],14))
    }
    $views=[Scope]::Frames($apps.profile.Id)
    foreach($h in $views){Set-Drawer $h $true}
    Send-To ([Scope]::GetDlgItem($views[0],31)) 256 13
    Await-State 'live quiet only' {[Scope]::Quiet($views,$true)}
    if([IO.Directory]::Exists($marker)){throw 'Implicit profile write'}
    $save=[Scope]::GetDlgItem($views[1],33)
    if(![Scope]::IsWindowVisible($save) -or [Scope]::Text($save) -ne 'Save default'){throw 'Save control unavailable'}
    # Only scope_probe honors this gate. The writer must keep the original
    # choice while both native window threads continue handling keyboard input.
    $hold=Join-Path $profileDir 'hold-save'
    [IO.File]::WriteAllText($hold,'')
    $null=[Scope]::List($save,0xf5,[intptr]::Zero,[intptr]::Zero)
    try {
        Await-State 'pending save on both frames' {
            foreach($h in $views){
                if([Scope]::Text([Scope]::GetDlgItem($h,32)) -ne 'Saving alert settings...' -or
                    [Scope]::IsWindowEnabled([Scope]::GetDlgItem($h,33)) -or
                    [Scope]::IsWindowEnabled([Scope]::GetDlgItem($h,34))){return $false}
            }
            return $true
        }
        Set-Drawer $views[1] $false
        Set-Drawer $views[1] $true
        if([Scope]::IsWindowEnabled($save)){throw 'Reopen allowed concurrent save'}
        # Try to reset from the sibling even though the native button is disabled.
        Send-To ([Scope]::GetDlgItem($views[0],34)) 256 13
        foreach($trial in 0..20){
            $side=if($trial%4 -in 0,1){1}else{0}
            $enabled=($trial%2 -eq 1)
            $check=[Scope]::GetDlgItem($views[$side],31)
            $status='failed'
            $timer=[Diagnostics.Stopwatch]::StartNew()
            try {
                Send-To $check 256 13
                Await-State "held write $trial" {[Scope]::Quiet($views,$enabled)}
                $timer.Stop()
                if([IO.Directory]::Exists($marker) -or [Scope]::Text([Scope]::GetDlgItem($views[1],32)) -ne 'Saving alert settings...'){
                    throw 'Write finished before gate release'
                }
                $status='ok'
            } finally {
                $timer.Stop()
                $rows.Add([pscustomobject]@{variant='quiet-held';trial=$trial;side=$side;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    } finally {
        [IO.File]::Delete($hold)
    }
    Await-State 'saved startup label on both displays' {
        foreach($h in $views){
            if([Scope]::Text([Scope]::GetDlgItem($h,32)) -ne 'Startup: Quiet' -or
                ![Scope]::IsWindowEnabled([Scope]::GetDlgItem($h,33)) -or
                ![Scope]::IsWindowEnabled([Scope]::GetDlgItem($h,34))){return $false}
        }
        [IO.Directory]::Exists($marker) -and [Scope]::Quiet($views,$false)
    }
    $a=@($rows|Where-Object {$_.variant -eq 'quiet-held' -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 20){throw 'Missing pending write samples'}
    Write-Host "PREF quiet-held n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    Write-Host 'PREF PASS pending write, sibling exclusion, Escape, reopen, keyboard, captured default and live override'
    Close-Frames $apps.profile

    # A held startup read must leave the folder usable and permit exit.
    $readGate=Join-Path $profileDir 'hold-load'
    foreach($scenario in 'exit','restore','override'){
        [IO.File]::WriteAllText($readGate,'')
        $multi=$scenario -eq 'override'
        $launch=if($multi){$prefix+'--per-monitor '+$plain}else{$prefix+$plain}
        try {
            $apps.profile=Start-Process "$PSScriptRoot\local-events.exe" -ArgumentList $launch -PassThru
            Await-State "held startup $scenario" {
                $live=[Scope]::Frames($apps.profile.Id)
                if($live.Length -ne (1+[int]$multi)){return $false}
                foreach($h in $live){
                    if($multi){
                        if(![Scope]::IsWindowVisible([Scope]::GetDlgItem($h,14))){return $false}
                    }elseif(![Scope]::Folder($h,$listing,128)){return $false}
                    if([Scope]::Text([Scope]::GetDlgItem($h,25)) -ne 'Loading (F9)'){return $false}
                }
                return $true
            }
            $views=[Scope]::Frames($apps.profile.Id)
            if($scenario -eq 'exit'){
                Close-Frames $apps.profile
                continue
            }
            foreach($h in $views){Set-Drawer $h $true}
            Await-State 'read-only startup controls' {
                foreach($h in $views){
                    if([Scope]::Text([Scope]::GetDlgItem($h,32)) -ne 'Loading alert settings...' -or
                       [Scope]::IsWindowEnabled([Scope]::GetDlgItem($h,33)) -or
                       [Scope]::IsWindowEnabled([Scope]::GetDlgItem($h,34))){return $false}
                }
                return $true
            }
            if($multi){
                # End with alerts on after an explicit on/off cycle. The stored
                # default is quiet and must survive for the next launch.
                Send-To ([Scope]::GetDlgItem($views[0],34)) 256 13
                foreach($trial in 0..21){
                    $side=if($trial%4 -in 0,1){1}else{0}
                    $enabled=($trial%2 -eq 0)
                    $check=[Scope]::GetDlgItem($views[$side],31)
                    $status='failed'
                    $timer=[Diagnostics.Stopwatch]::StartNew()
                    try {
                        Send-To $check 256 13
                        Await-State "held read $trial" {[Scope]::Quiet($views,$enabled)}
                        $timer.Stop()
                        if(![IO.Directory]::Exists($marker) -or [Scope]::Text([Scope]::GetDlgItem($views[0],32)) -ne 'Loading alert settings...'){
                            throw 'Profile changed during a held read'
                        }
                        $status='ok'
                    } finally {
                        $timer.Stop()
                        $rows.Add([pscustomobject]@{variant='quiet-reading';trial=$trial;side=$side;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
                    }
                }
            }
        } finally {
            [IO.File]::Delete($readGate)
        }
        Await-State "completed startup $scenario" {
            foreach($h in $views){
                if([Scope]::Text([Scope]::GetDlgItem($h,32)) -ne 'Startup: Quiet' -or
                    ![Scope]::IsWindowEnabled([Scope]::GetDlgItem($h,33)) -or
                    ![Scope]::IsWindowEnabled([Scope]::GetDlgItem($h,34))){return $false}
            }
            [Scope]::Quiet($views,(!$multi))
        }
        Close-Frames $apps.profile
    }
    $a=@($rows|Where-Object {$_.variant -eq 'quiet-reading' -and $_.trial -ge 2 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
    if($a.Count -ne 20){throw 'Missing pending read samples'}
    Write-Host "PREF quiet-reading n=20 median_ms=$(($a[9]+$a[10])/2) p95_ms=$($a[18])"
    Write-Host 'PREF PASS held read, folder readiness, early exit, deferred restore, write exclusion and live override'

    # Same controls and marker in both profile variants. Only the startup
    # barrier differs. Keep the ordinary session as a separate reference.
    $syncExe=Join-Path $PSScriptRoot 'profile-sync.exe'
    rustc --edition 2021 -O --cfg sync_profile desktop.rs -o $syncExe
    if($LASTEXITCODE){throw 'Synchronous profile build failed'}
    foreach($trial in 0..10){
        $order=if($trial%2){'plain','profile','profile-sync'}else{'plain','profile-sync','profile'}
        foreach($kind in $order){
            $savedQuiet=($kind -ne 'plain')
            $exe=if($kind -eq 'profile-sync'){$syncExe}else{"$PSScriptRoot\desktop.exe"}
            $launch=if($savedQuiet){$prefix+$plain}else{$plain}
            $status='failed'
            $timer=[Diagnostics.Stopwatch]::StartNew()
            try {
                $apps.profile=Start-Process $exe -ArgumentList $launch -PassThru
                Await-State "restart $kind $trial" {
                    $live=[Scope]::Frames($apps.profile.Id)
                    $live.Length -eq 1 -and [Scope]::Folder($live[0],$listing,128) -and [Scope]::Quiet($live,$savedQuiet)
                }
                $timer.Stop()
                $h=([Scope]::Frames($apps.profile.Id))[0]
                if(([Scope]::GetDlgItem($h,33) -ne [intptr]::Zero) -ne $savedQuiet){throw 'Profile control scope'}
                if($trial -eq 10 -and $kind -eq 'profile'){
                    Set-Drawer $h $true
                    $reset=[Scope]::GetDlgItem($h,34)
                    if([Scope]::Text($reset) -ne 'Reset alerts'){throw 'Reset control unavailable'}
                    Send-To $reset 256 13
                    Await-State 'reset startup and live badge' {
                        [Scope]::Quiet(@($h),$false) -and [Scope]::Text([Scope]::GetDlgItem($h,32)) -eq 'Startup: Alerts on' -and
                            ![IO.Directory]::Exists($marker)
                    }
                }
                Close-Frames $apps.profile
                $status='ok'
            } finally {
                $timer.Stop()
                $rows.Add([pscustomobject]@{variant="restart-$kind";trial=$trial;side=$null;ms=$timer.Elapsed.TotalMilliseconds;status=$status})
            }
        }
    }
    foreach($kind in 'plain','profile-sync','profile'){
        $a=@($rows|Where-Object {$_.variant -eq "restart-$kind" -and $_.trial -gt 0 -and $_.status -eq 'ok'}|ForEach-Object {$_.ms}|Sort-Object)
        if($a.Count -ne 10){throw 'Missing restart timings'}
        Write-Host "PREF restart-$kind n=10 median_ms=$(($a[4]+$a[5])/2) p95_ms=$($a[9])"
    }
    [IO.File]::WriteAllText($marker,'foreign')
    $apps.profile=Start-Process "$PSScriptRoot\desktop.exe" -ArgumentList ($prefix+$plain) -PassThru
    Await-State 'invalid profile fallback' {
        $live=[Scope]::Frames($apps.profile.Id)
        $live.Length -eq 1 -and [Scope]::Folder($live[0],$listing,128) -and [Scope]::Quiet($live,$false)
    }
    $h=([Scope]::Frames($apps.profile.Id))[0]
    Set-Drawer $h $true
    Await-State 'fallback status' {[Scope]::Text([Scope]::GetDlgItem($h,32)) -eq 'Profile unavailable. Session only.'}
    Send-To ([Scope]::GetDlgItem($h,31)) 256 13
    Send-To ([Scope]::GetDlgItem($h,33)) 256 13
    Set-Drawer $h $false
    if(![Scope]::Quiet(@($h),$true) -or [IO.File]::ReadAllText($marker) -ne 'foreign'){throw 'Damaged profile modified'}
    Close-Frames $apps.profile
    Write-Host 'PREF PASS explicit save, shared status, session override, relaunch, reset and invalid profile fallback'
} catch {
    $rows.Add([pscustomobject]@{variant='pair';trial=-1;side=$null;ms=$null;status='failed'})
    throw
} finally {
    $rows|Export-Csv "$PSScriptRoot/task-scopes.csv" -NoTypeInformation
    $form.Dispose()
    foreach($app in $apps.Values){Close-Frames $app}
    Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue
}
