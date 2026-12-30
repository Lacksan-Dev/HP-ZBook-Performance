# Disposable desktop only. No window titles, paths or handles go into evidence.
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class Tasks {
 [DllImport("user32.dll",EntryPoint="SendMessageW",CharSet=CharSet.Unicode,ExactSpelling=true)]
 static extern IntPtr Read(IntPtr h,int msg,IntPtr size,System.Text.StringBuilder text);
 public static bool CountMatches(IntPtr frame,IntPtr list){
    var label=new System.Text.StringBuilder(64);
    Read(GetDlgItem(frame,36),13,(IntPtr)64,label);
    int count=SelectItem(list,0x18b,IntPtr.Zero,IntPtr.Zero).ToInt32();
    return label.ToString()==count+(count==1?" window":" windows");
 }
 [DllImport("user32.dll")] public static extern IntPtr GetDlgItem(IntPtr parent,int id);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll",CharSet=CharSet.Unicode)] public static extern IntPtr SendMessage(IntPtr h,int msg,IntPtr w,string str);
 [DllImport("user32.dll",EntryPoint="SendMessageW")] public static extern IntPtr SelectItem(IntPtr h,int msg,IntPtr w,IntPtr l);
 [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
}
'@
function Wait-Condition($label,[scriptblock]$check) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        [Windows.Forms.Application]::DoEvents()
        if ($p.HasExited) { throw 'Desktop exited during UI test' }
        if (& $check) { return }
        Start-Sleep -Milliseconds 15
    } while ($clock.ElapsedMilliseconds -lt 5000)
    throw "Timed out waiting for $label"
}
function Find-Task([string]$title) {
    return [Tasks]::SendMessage($list,0x1a2,[intptr](-1),$title).ToInt32()
}
function Enter-Control($control) {
    if (![Tasks]::PostMessage($control,0x100,[intptr]13,[intptr]1)) {throw 'Enter failed'}
}
$fixture = New-Object Windows.Forms.Form
$initial = 'Lab-' + [guid]::NewGuid().ToString('N')
$renamed = $initial + '-updated'
$p = Start-Process -FilePath "$PSScriptRoot\desktop.exe" -ArgumentList ('"'+$PSScriptRoot+'"') -PassThru
try {
    Wait-Condition 'desktop' { $p.Refresh(); $p.MainWindowTitle -like 'Lacksan | *' }
    $frame=$p.MainWindowHandle
    $list=[Tasks]::GetDlgItem($frame,9)
    $all=[Tasks]::GetDlgItem($frame,24)
    if ($list -eq [intptr]::Zero -or $all -eq [intptr]::Zero) {throw 'Missing task controls'}
    Enter-Control $all
    Wait-Condition 'All' { $p.Refresh(); $p.MainWindowTitle -eq 'Lacksan | Windows' }
    $fixture.Text=$initial
    $fixture.Show()
    Wait-Condition 'new window' { (Find-Task $initial) -ge 0 }
    Wait-Condition 'window count after open' { [Tasks]::CountMatches($frame,$list) }
    $index=Find-Task $initial
    $null=[Tasks]::SelectItem($list,0x186,[intptr]$index,[intptr]::Zero)
    $fixture.Text=$renamed
    Wait-Condition 'renamed window' { (Find-Task $renamed) -ge 0 -and (Find-Task $initial) -lt 0 }
    $selected=[Tasks]::SelectItem($list,0x188,[intptr]::Zero,[intptr]::Zero).ToInt32()
    if ($selected -ne (Find-Task $renamed)) {throw 'Selection lost during title change'}
    $fixture.WindowState=[Windows.Forms.FormWindowState]::Minimized
    Wait-Condition 'minimize' { [Tasks]::IsIconic($fixture.Handle) }
    Enter-Control $list
    Wait-Condition 'restore' { ![Tasks]::IsIconic($fixture.Handle) }
    $fixture.Close()
    Wait-Condition 'closed window' { (Find-Task $renamed) -lt 0 }
    Wait-Condition 'window count after close' { [Tasks]::CountMatches($frame,$list) }
    Write-Host 'STATUS PASS task count after open and close'
    Write-Host 'TASKS PASS live create, rename, retained selection, minimized restore, close'
} finally {
    $fixture.Dispose()
    if (!$p.HasExited) {
        $null=$p.CloseMainWindow()
        if (!$p.WaitForExit(2000)) { $p.Kill() }
    }
}
